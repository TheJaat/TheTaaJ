//===-- source/Host/taaj/Host.cpp -----------------------------------------===//
//
// Part of the LLVM Project, under the Apache License v2.0 with LLVM Exceptions.
// See https://llvm.org/LICENSE.txt for license information.
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//

// TheTaaJ's (K262). LLDB debugs a program on TheTaaJ through the
// machine's own debugserver (gdb-remote), which finds and starts
// processes itself; the lldb program does not look at other processes.
// TheTaaJ gives a process no way to read another's arguments or owner
// unless it holds a handle to it (its rights are handles), so these
// find nothing, as on a system that keeps its process list to itself.

#include "lldb/Host/Host.h"
#include "lldb/Utility/ProcessInfo.h"
#include "lldb/Utility/Status.h"

using namespace lldb;
using namespace lldb_private;

uint32_t Host::FindProcessesImpl(const ProcessInstanceInfoMatch &match_info,
                                 ProcessInstanceInfoList &process_infos) {
  (void)match_info;
  process_infos.clear();
  return 0;
}

bool Host::GetProcessInfo(lldb::pid_t pid, ProcessInstanceInfo &process_info) {
  (void)pid;
  process_info.Clear();
  return false;
}

Status Host::ShellExpandArguments(ProcessLaunchInfo &launch_info) {
  (void)launch_info;
  return Status::FromErrorString("not on TheTaaJ: the arguments are given as "
                                 "they are, without a shell to expand them");
}
