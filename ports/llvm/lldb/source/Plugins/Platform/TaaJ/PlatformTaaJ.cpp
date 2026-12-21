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

#include "lldb/Core/Debugger.h"
#include "lldb/Core/PluginManager.h"
#include "lldb/Host/HostInfo.h"
#include "lldb/Target/Process.h"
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

// None named yet: TheTaaJ's signal handler is entered through libc's
// __taaj_signal_entry with the kernel's context (libc/c/signal.c), not a
// Linux-style frame LLDB could unwind as a trap handler's.
void PlatformTaaJ::CalculateTrapHandlerSymbolNames() {}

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
