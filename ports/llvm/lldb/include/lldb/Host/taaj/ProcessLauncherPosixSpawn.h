//===-- ProcessLauncherPosixSpawn.h -----------------------------*- C++ -*-===//
//
// Part of the LLVM Project, under the Apache License v2.0 with LLVM Exceptions.
// See https://llvm.org/LICENSE.txt for license information.
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//

// TheTaaJ's (K262): programs are started with posix_spawn - TheTaaJ has
// no fork - and never for debugging here: the machine's debugserver
// starts those (gdb-remote).

#ifndef LLDB_HOST_TAAJ_PROCESSLAUNCHERPOSIXSPAWN_H
#define LLDB_HOST_TAAJ_PROCESSLAUNCHERPOSIXSPAWN_H

#include "lldb/Host/ProcessLauncher.h"

namespace lldb_private {

class ProcessLauncherPosixSpawn : public ProcessLauncher {
public:
  HostProcess LaunchProcess(const ProcessLaunchInfo &launch_info,
                            Status &error) override;
};

} // end of namespace lldb_private

#endif
