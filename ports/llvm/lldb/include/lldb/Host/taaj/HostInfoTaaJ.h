//===-- HostInfoTaaJ.h ------------------------------------------*- C++ -*-===//
//
// Part of the LLVM Project, under the Apache License v2.0 with LLVM Exceptions.
// See https://llvm.org/LICENSE.txt for license information.
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//

// TheTaaJ's (K262): what LLDB asks of the system it runs on - its version,
// and the lldb program's own file. The rest is POSIX's.

#ifndef LLDB_HOST_TAAJ_HOSTINFOTAAJ_H
#define LLDB_HOST_TAAJ_HOSTINFOTAAJ_H

#include "lldb/Host/posix/HostInfoPosix.h"
#include "lldb/Utility/FileSpec.h"
#include "llvm/Support/VersionTuple.h"
#include <optional>
#include <string>

namespace lldb_private {

class HostInfoTaaJ : public HostInfoPosix {
public:
  static llvm::VersionTuple GetOSVersion();
  static std::optional<std::string> GetOSBuildString();
  static FileSpec GetProgramFileSpec();
};
} // namespace lldb_private

#endif
