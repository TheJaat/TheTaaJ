//===-- PlatformTaaJ.cpp --------------------------------------------------===//
//
// Part of the LLVM Project, under the Apache License v2.0 with LLVM Exceptions.
// See https://llvm.org/LICENSE.txt for license information.
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//

// Modelled on PlatformOpenBSD.cpp. LLVM's triples have no TheTaaJ (its
// programs are x86_64-unknown-taaj, the OS unknown), so the platform is
// taken for an unknown OS on a TheTaaJ host, as OpenBSD's is on OpenBSD.

#include "PlatformTaaJ.h"
#include "lldb/Host/Config.h"

#include <cstdio>
#include <sys/utsname.h>

#include "Utility/ARM64_DWARF_Registers.h"
#include "lldb/Core/Debugger.h"
#include "lldb/Core/PluginManager.h"
#include "lldb/Host/HostInfo.h"
#include "lldb/Target/Process.h"
#include "lldb/Symbol/UnwindPlan.h"
#include "lldb/Target/Target.h"
#include "lldb/Utility/FileSpec.h"
#include "lldb/Utility/LLDBLog.h"
#include "lldb/Utility/Log.h"
#include "lldb/Utility/State.h"
#include "lldb/Utility/Status.h"
#include "lldb/Utility/StreamString.h"

// mmap's flags, as TheTaaJ's C library has them (libc/include/sys/mman.h):
// what an expression's memory in the program is asked for with.
#define TAAJ_MAP_PRIVATE 0x02
#define TAAJ_MAP_ANON 0x20

using namespace lldb;
using namespace lldb_private;
using namespace lldb_private::platform_taaj;

LLDB_PLUGIN_DEFINE(PlatformTaaJ)

static uint32_t g_initialize_count = 0;

PlatformSP PlatformTaaJ::CreateInstance(bool force, const ArchSpec *arch) {
  Log *log = GetLog(LLDBLog::Platform);
  LLDB_LOG(log, "force = {0}, arch=({1}, {2})", force,
           arch ? arch->GetArchitectureName() : "<null>",
           arch ? arch->GetTriple().getTriple() : "<null>");

  bool create = force;
#if defined(__TAAJ__)
  // An unknown OS, only when none was named (as OpenBSD's): a program's
  // ELF names none. One named - x86_64-unknown-none, a kernel debugged
  // through QEMU's gdbstub - is not TheTaaJ's.
  if (!create && arch && arch->IsValid())
    create = arch->GetTriple().getOS() == llvm::Triple::UnknownOS &&
             !arch->TripleOSWasSpecified();
#endif
  LLDB_LOG(log, "create = {0}", create);
  if (create)
    return PlatformSP(new PlatformTaaJ(false));
  return PlatformSP();
}

llvm::StringRef PlatformTaaJ::GetPluginDescriptionStatic(bool is_host) {
  if (is_host)
    return "Local TheTaaJ user platform plug-in.";
  return "Remote TheTaaJ user platform plug-in.";
}

void PlatformTaaJ::Initialize() {
  Platform::Initialize();

  if (g_initialize_count++ == 0) {
#if defined(__TAAJ__)
    PlatformSP default_platform_sp(new PlatformTaaJ(true));
    default_platform_sp->SetSystemArchitecture(HostInfo::GetArchitecture());
    Platform::SetHostPlatform(default_platform_sp);
#endif
    PluginManager::RegisterPlugin(PlatformTaaJ::GetPluginNameStatic(false),
                                  PlatformTaaJ::GetPluginDescriptionStatic(false),
                                  PlatformTaaJ::CreateInstance, nullptr);
  }
}

void PlatformTaaJ::Terminate() {
  if (g_initialize_count > 0) {
    if (--g_initialize_count == 0)
      PluginManager::UnregisterPlugin(PlatformTaaJ::CreateInstance);
  }

  PlatformPOSIX::Terminate();
}

PlatformTaaJ::PlatformTaaJ(bool is_host) : PlatformPOSIX(is_host) {
  if (is_host) {
    m_supported_architectures.push_back(HostInfo::GetArchitecture());
  } else {
    m_supported_architectures = CreateArchList(
        {llvm::Triple::x86_64, llvm::Triple::aarch64}, llvm::Triple::UnknownOS);
  }
}

std::vector<ArchSpec>
PlatformTaaJ::GetSupportedArchitectures(const ArchSpec &process_host_arch) {
  if (m_remote_platform_sp)
    return m_remote_platform_sp->GetSupportedArchitectures(process_host_arch);
  return m_supported_architectures;
}

void PlatformTaaJ::GetStatus(Stream &strm) {
  Platform::GetStatus(strm);

  if (IsHost()) {
    struct utsname un;

    if (uname(&un))
      return;

    strm.Printf("    Kernel: %s\n", un.sysname);
    strm.Printf("   Release: %s\n", un.release);
    strm.Printf("   Version: %s\n", un.version);
  }
}

// Programs are debugged by debugserver ("gdb-remote PORT"), not by lldb
// itself: TheTaaJ's debugging is by handles (entry 170), which only the
// program's starter holds.
bool PlatformTaaJ::CanDebugProcess() { return false; }

// TheTaaJ's signal handlers are run by libc's __taaj_signal_entry
// (libc/c/signal.c), which the kernel starts with the interrupted code's
// registers saved on the stack (k262-4). A frame of it is the trap
// handler's: the frame above it is the code the signal interrupted, its
// registers in that context (GetTrapHandlerUnwindPlan).
void PlatformTaaJ::CalculateTrapHandlerSymbolNames() {
  m_trap_handlers.push_back(ConstString("__taaj_signal_entry"));
}

// The kernel's context (abi::signal::Context, the kernel's abi crate):
// 31 registers of 8 bytes, then sp at 248 and pc at 256. On x86-64 the
// 31 are rax, rbx, rcx, rdx, rsi, rdi, rbp, r8-r15 (the rest unused);
// on AArch64 x0-x30. __taaj_signal_entry is started with the stack
// pointer at the context, and its first instruction copies the context's
// address into a register the C code it calls keeps (callee-saved): rbx
// (`mov %rsi, %rbx`, after a one-byte `cld`: from offset 4), x19 (`mov
// x19, x1`: from offset 4). Its stack pointer moves from its second
// instruction on (x86-64's from its fourth), so the context is found from
// sp before offset 4 and from that register after.
static constexpr int32_t g_context_sp = 31 * 8;
static constexpr int32_t g_context_pc = 32 * 8;
static constexpr int32_t g_context_kept_from = 4;

static lldb::UnwindPlanSP MakeSignalEntryPlan(
    uint32_t sp, uint32_t kept, uint32_t pc,
    const std::vector<std::pair<uint32_t, int32_t>> &registers,
    const char *name) {
  auto plan = std::make_shared<UnwindPlan>(eRegisterKindDWARF);
  for (auto [offset, base] : {std::pair<int32_t, uint32_t>(0, sp),
                              std::pair<int32_t, uint32_t>(
                                  g_context_kept_from, kept)}) {
    UnwindPlan::Row row;
    row.SetOffset(offset);
    // The CFA is the context itself; every register is read from it.
    row.GetCFAValue().SetIsRegisterPlusOffset(base, 0);
    for (auto [reg, at] : registers)
      row.SetRegisterLocationToAtCFAPlusOffset(reg, at, false);
    row.SetRegisterLocationToAtCFAPlusOffset(sp, g_context_sp, false);
    row.SetRegisterLocationToAtCFAPlusOffset(pc, g_context_pc, false);
    plan->AppendRow(std::move(row));
  }
  plan->SetSourceName(name);
  plan->SetSourcedFromCompiler(eLazyBoolYes);
  plan->SetUnwindPlanValidAtAllInstructions(eLazyBoolYes);
  plan->SetUnwindPlanForSignalTrap(eLazyBoolYes);
  plan->SetReturnAddressRegister(pc);
  return plan;
}

lldb::UnwindPlanSP PlatformTaaJ::GetTrapHandlerUnwindPlan(const ArchSpec &arch,
                                                          ConstString name) {
  if (name != "__taaj_signal_entry")
    return {};
  const llvm::Triple &triple = arch.GetTriple();
  if (triple.getArch() == llvm::Triple::x86_64) {
    // DWARF's numbers (the System V x86-64 psABI): rax 0, rdx 1, rcx 2,
    // rbx 3, rsi 4, rdi 5, rbp 6, rsp 7, r8-r15 8-15, the return address
    // (rip) 16 - each at its place in the context.
    std::vector<std::pair<uint32_t, int32_t>> registers = {
        {0, 0 * 8}, {3, 1 * 8}, {2, 2 * 8}, {1, 3 * 8},
        {4, 4 * 8}, {5, 5 * 8}, {6, 6 * 8}};
    for (uint32_t r = 8; r <= 15; r++)
      registers.push_back({r, static_cast<int32_t>((r - 1) * 8)});
    return MakeSignalEntryPlan(7, 3, 16, registers,
                               "x86_64 TheTaaJ signal context");
  }
  if (triple.isAArch64()) {
    std::vector<std::pair<uint32_t, int32_t>> registers;
    for (uint32_t r = arm64_dwarf::x0; r <= arm64_dwarf::x30; r++)
      registers.push_back({r, static_cast<int32_t>(r * 8)});
    return MakeSignalEntryPlan(arm64_dwarf::sp, arm64_dwarf::x19,
                               arm64_dwarf::pc, registers,
                               "AArch64 TheTaaJ signal context");
  }
  return {};
}

MmapArgList PlatformTaaJ::GetMmapArgumentList(const ArchSpec &arch,
                                              addr_t addr, addr_t length,
                                              unsigned prot, unsigned flags,
                                              addr_t fd, addr_t offset) {
  uint64_t flags_platform = 0;

  if (flags & eMmapFlagsPrivate)
    flags_platform |= TAAJ_MAP_PRIVATE;
  if (flags & eMmapFlagsAnon)
    flags_platform |= TAAJ_MAP_ANON;

  MmapArgList args({addr, length, prot, flags_platform, fd, offset});
  return args;
}
