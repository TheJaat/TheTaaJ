//===-- ProcessLauncherPosixSpawn.cpp -------------------------------------===//
//
// Part of the LLVM Project, under the Apache License v2.0 with LLVM Exceptions.
// See https://llvm.org/LICENSE.txt for license information.
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//

// What ProcessLauncherPosixFork does in its child, as posix_spawn's file
// actions and attributes: the descriptors closed, duplicated and opened,
// the working directory, a process group of its own, no signals blocked.

#include "lldb/Host/taaj/ProcessLauncherPosixSpawn.h"
#include "lldb/Host/FileAction.h"
#include "lldb/Host/HostProcess.h"
#include "lldb/Host/ProcessLaunchInfo.h"
#include "lldb/Utility/Status.h"

#include <cerrno>
#include <csignal>
#include <cstring>
#include <spawn.h>
#include <string>
#include <vector>

using namespace lldb;
using namespace lldb_private;

namespace {
// The spawn's file actions and attributes, given back however it ends.
struct Spawn {
  posix_spawn_file_actions_t actions;
  posix_spawnattr_t attributes;
  bool have_actions = false, have_attributes = false;
  ~Spawn() {
    if (have_actions)
      posix_spawn_file_actions_destroy(&actions);
    if (have_attributes)
      posix_spawnattr_destroy(&attributes);
  }
};
} // namespace

static Status Failed(const char *what, int code) {
  return Status::FromErrorStringWithFormat("%s failed: %s", what,
                                           ::strerror(code));
}

HostProcess
ProcessLauncherPosixSpawn::LaunchProcess(const ProcessLaunchInfo &launch_info,
                                         Status &error) {
  if (launch_info.GetFlags().Test(eLaunchFlagDebug)) {
    error = Status::FromErrorString(
        "lldb on TheTaaJ does not start programs to debug them: debugserver "
        "does (\"debugserver PORT PROGRAM\", then \"gdb-remote PORT\")");
    return HostProcess();
  }

  Spawn spawn;
  int code = posix_spawn_file_actions_init(&spawn.actions);
  if (code) {
    error = Failed("posix_spawn_file_actions_init", code);
    return HostProcess();
  }
  spawn.have_actions = true;
  code = posix_spawnattr_init(&spawn.attributes);
  if (code) {
    error = Failed("posix_spawnattr_init", code);
    return HostProcess();
  }
  spawn.have_attributes = true;

  // The paths must outlive the spawn: the actions keep pointers to them.
  std::vector<std::string> paths;
  paths.reserve(launch_info.GetNumFileActions());
  for (size_t i = 0; i < launch_info.GetNumFileActions(); ++i) {
    const FileAction &action = *launch_info.GetFileActionAtIndex(i);
    switch (action.GetAction()) {
    case FileAction::eFileActionClose:
      code = posix_spawn_file_actions_addclose(&spawn.actions, action.GetFD());
      break;
    case FileAction::eFileActionDuplicate:
      code = posix_spawn_file_actions_adddup2(&spawn.actions, action.GetFD(),
                                              action.GetActionArgument());
      break;
    case FileAction::eFileActionOpen:
      paths.push_back(action.GetFileSpec().GetPath());
      code = posix_spawn_file_actions_addopen(
          &spawn.actions, action.GetFD(), paths.back().c_str(),
          action.GetActionArgument(), 0666);
      break;
    case FileAction::eFileActionNone:
      code = 0;
      break;
    }
    if (code) {
      error = Failed("a file action", code);
      return HostProcess();
    }
  }

  std::string directory = launch_info.GetWorkingDirectory().GetPath();
  if (!directory.empty()) {
    code = posix_spawn_file_actions_addchdir(&spawn.actions, directory.c_str());
    if (code) {
      error = Failed("posix_spawn_file_actions_addchdir", code);
      return HostProcess();
    }
  }

  // As the fork launcher's child: no signal blocked, and a process group
  // of its own if asked for.
  short flags = POSIX_SPAWN_SETSIGMASK;
  sigset_t none;
  sigemptyset(&none);
  code = posix_spawnattr_setsigmask(&spawn.attributes, &none);
  if (!code && launch_info.GetFlags().Test(
                   eLaunchFlagLaunchInSeparateProcessGroup)) {
    flags |= POSIX_SPAWN_SETPGROUP;
    code = posix_spawnattr_setpgroup(&spawn.attributes, 0);
  }
  if (!code)
    code = posix_spawnattr_setflags(&spawn.attributes, flags);
  if (code) {
    error = Failed("posix_spawnattr", code);
    return HostProcess();
  }

  std::string executable = launch_info.GetExecutableFile().GetPath();
  const char **argv = launch_info.GetArguments().GetConstArgumentVector();
  Environment::Envp envp = launch_info.GetEnvironment().getEnvp();
  ::pid_t pid = LLDB_INVALID_PROCESS_ID;
  code = ::posix_spawn(&pid, executable.c_str(), &spawn.actions,
                       &spawn.attributes, const_cast<char *const *>(argv),
                       envp.get());
  if (code) {
    // E2BIG: TheTaaJ sends the arguments and the environment in one
    // request to init, 1024 bytes (libc/include/spawn.h).
    error = Status::FromErrorStringWithFormat("posix_spawn of %s failed: %s",
                                              executable.c_str(),
                                              ::strerror(code));
    return HostProcess();
  }
  error.Clear();
  return HostProcess(pid);
}
