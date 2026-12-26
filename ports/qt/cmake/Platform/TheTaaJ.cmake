# TheTaaJ, for a cross build of Qt by the host's own CMake (ports/qt,
# tools/build-qt.sh): what CMake needs to know of the system it builds
# for. The host's CMake has no Platform/TheTaaJ.cmake of its own (the
# CMake port's is in its patch, for the cmake that runs on TheTaaJ), so
# the build script puts this directory on CMAKE_MODULE_PATH.
#
# Programs are static ELF files; libraries are static archives (Qt is
# built static first: the user's choice, 2026-12-26).

set_property(GLOBAL PROPERTY TARGET_SUPPORTS_SHARED_LIBS FALSE)

set(UNIX 1)
set(CMAKE_DL_LIBS "")

set(CMAKE_EXECUTABLE_SUFFIX "")
set(CMAKE_STATIC_LIBRARY_PREFIX "lib")
set(CMAKE_STATIC_LIBRARY_SUFFIX ".a")
set(CMAKE_FIND_LIBRARY_PREFIXES "lib")
set(CMAKE_FIND_LIBRARY_SUFFIXES ".a")
