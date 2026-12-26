//===-- PlatformTaaJ.h ------------------------------------------*- C++ -*-===//
//
// Part of the LLVM Project, under the Apache License v2.0 with LLVM Exceptions.
// See https://llvm.org/LICENSE.txt for license information.
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//

// TheTaaJ's (K262): the host platform of an lldb running on TheTaaJ, as
// PlatformOpenBSD is OpenBSD's. It debugs nothing itself (CanDebugProcess):
// the machine's debugserver does, through gdb-remote.

#ifndef LLDB_SOURCE_PLUGINS_PLATFORM_TAAJ_PLATFORMTAAJ_H
#define LLDB_SOURCE_PLUGINS_PLATFORM_TAAJ_PLATFORMTAAJ_H

#include "Plugins/Platform/POSIX/PlatformPOSIX.h"

namespace lldb_private {
namespace platform_taaj {

class PlatformTaaJ : public PlatformPOSIX {
public:
  PlatformTaaJ(bool is_host);

  static void Initialize();

  static void Terminate();

  static lldb::PlatformSP CreateInstance(bool force, const ArchSpec *arch);

  static llvm::StringRef GetPluginNameStatic(bool is_host) {
    return is_host ? Platform::GetHostPlatformName() : "remote-taaj";
  }

  static llvm::StringRef GetPluginDescriptionStatic(bool is_host);

  llvm::StringRef GetPluginName() override {
    return GetPluginNameStatic(IsHost());
  }

  llvm::StringRef GetDescription() override {
    return GetPluginDescriptionStatic(IsHost());
  }

  void GetStatus(Stream &strm) override;

  std::vector<ArchSpec>
  GetSupportedArchitectures(const ArchSpec &process_host_arch) override;

  bool CanDebugProcess() override;

  void CalculateTrapHandlerSymbolNames() override;

  lldb::UnwindPlanSP GetTrapHandlerUnwindPlan(const ArchSpec &arch,
                                              ConstString name) override;

  MmapArgList GetMmapArgumentList(const ArchSpec &arch, lldb::addr_t addr,
                                  lldb::addr_t length, unsigned prot,
                                  unsigned flags, lldb::addr_t fd,
                                  lldb::addr_t offset) override;

  std::vector<ArchSpec> m_supported_architectures;
};

} // namespace platform_taaj
} // namespace lldb_private

#endif // LLDB_SOURCE_PLUGINS_PLATFORM_TAAJ_PLATFORMTAAJ_H
