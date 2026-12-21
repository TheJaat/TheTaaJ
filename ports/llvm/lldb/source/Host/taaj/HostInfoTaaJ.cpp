//===-- HostInfoTaaJ.cpp --------------------------------------------------===//
//
// Part of the LLVM Project, under the Apache License v2.0 with LLVM Exceptions.
// See https://llvm.org/LICENSE.txt for license information.
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//

#include "lldb/Host/taaj/HostInfoTaaJ.h"

#include "llvm/Support/FileSystem.h"

#include <cinttypes>
#include <cstdio>
#include <cstring>
#include <sys/utsname.h>

using namespace lldb_private;

// The kernel's release, from uname ("0.1"), as the BSDs read theirs.
llvm::VersionTuple HostInfoTaaJ::GetOSVersion() {
  struct utsname un;
  ::memset(&un, 0, sizeof(un));
  if (::uname(&un) < 0)
    return llvm::VersionTuple();

  uint32_t major, minor;
  switch (::sscanf(un.release, "%" SCNu32 ".%" SCNu32, &major, &minor)) {
  case 1:
    return llvm::VersionTuple(major);
  case 2:
    return llvm::VersionTuple(major, minor);
  }
  return llvm::VersionTuple();
}

// uname's version: which build of the kernel this is.
std::optional<std::string> HostInfoTaaJ::GetOSBuildString() {
  struct utsname un;
  ::memset(&un, 0, sizeof(un));
  if (::uname(&un) < 0 || un.version[0] == '\0')
    return std::nullopt;
  return std::string(un.version);
}

// The file lldb was started from: TheTaaJ tells every program (its C
// library's __taaj_executable), and LLVM's Support asks it there.
FileSpec HostInfoTaaJ::GetProgramFileSpec() {
  static FileSpec g_program_filespec;
  if (!g_program_filespec) {
    std::string path = llvm::sys::fs::getMainExecutable(nullptr, nullptr);
    if (!path.empty())
      g_program_filespec.SetFile(path, FileSpec::Style::native);
  }
  return g_program_filespec;
}
