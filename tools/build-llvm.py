#!/usr/bin/env python3
"""build-llvm.py - LLVM (ports/llvm/llvm), cross-compiled for TheTaaJ.

    usage: build-llvm.py ARCH OUT CXXFLAGS CFLAGS TOOL...

    ARCH      x86_64 or aarch64
    OUT       the directory to build in (made if need be)
    CXXFLAGS  clang's flags for a TheTaaJ C++ program, include paths and
              all (TAAJ_LLVM_CXXFLAGS in the Makefile)
    CFLAGS    the same for C (LLVM has a few C files: BLAKE3)
    TOOL      the programs to build: llvm-tblgen, llc, llvm-mc, llvm-ar,
              llvm-objcopy, llvm-nm, clang, lld, lldb;
              or lib:NAME, a library (lib:X86CodeGen, lib:ipo) and those it
              needs, archived as OUT/lib/libLLVMNAME.a too and linked into
              nothing: rustc's LLVM (J21, tools/build-rustc.sh)

LLVM_PROJECT in the environment is the llvm-project tree to build
(default ports/llvm): rustc's own fork of the same release is built so,
with TheTaaJ's changes to it the same as ports/llvm's. LLVM_VERSION_SUFFIX
and LLVM_REVISION (and LLVM_REPOSITORY) are then those rustc's release
was built with, as CMake's LLVM_VERSION_SUFFIX and LLVM_FORCE_VC_REVISION
would set them: "23.1.5-rust-1.100.0-stable" and the fork's commit are
written into what LLVM makes (the producer of a bitcode module's symbol
table), and rustc's output on TheTaaJ must be the host's byte for byte.
LLVM_ENABLE_THREADS=1 builds it with threads (ports/llvm/taaj/llvm-config.txt
has it without): rustc runs LLVM on threads of its own and refuses an LLVM
that has none. LLVM_NATIVE_TARGET=1 names the CPU's own target as the
native one (llvm-jit64: a JIT's InitializeNativeTarget needs it).

Clang (ports/llvm/clang) is built the same way, beside LLVM: its
libraries are found in its CMakeLists.txt files as LLVM's are, and
its TableGen jobs are run with the host's clang-tblgen of the same
release (CLANG_TBLGEN), from tools/build-host-llvm.sh. A directory of Clang's is named here as LLVM's
are, from ports/llvm/llvm: "../clang/lib/AST". lld (ports/llvm/lld)
likewise, with its ELF linker ("../lld/ELF") and, since selfbuild-3, its
COFF one ("../lld/COFF": lld-link, which links the UEFI loaders). And LLDB
(ports/llvm/lldb, K262): its libraries are add_lldb_library's, its
TableGen jobs lldb_tablegen's, run with the host's lldb-tblgen
(LLDB_TBLGEN, tools/build-host-lldb-tblgen.sh); and since which files
its Host layer is made of is decided by if()s, LLDB's CMakeLists.txt
are read with their if()s followed, the variables they ask being
ports/llvm/taaj/lldb-config.txt's (followed_calls; LLVM's files are
read so only where a macro gathers a library's files).

LLVM's own build is CMake, which TheTaaJ's host does not have and which
does not know TheTaaJ. What CMake would do for this configuration is
small enough to do here, and its CMakeLists.txt files - kept in
ports/llvm - still say what to do:

  1. Configure: the headers CMake writes from templates
     (include/llvm/Config/*.cmake and *.in), with the values in
     ports/llvm/taaj/llvm-config.txt.
  2. TableGen: every `tablegen(LLVM out.inc -gen-...)` of the
     directories a library needs, run with the host's llvm-tblgen of
     the same release (LLVM_TBLGEN), into OUT/gen.
  3. Compile each library's sources - the .cpp and .c files listed in
     its add_llvm_component_library(...) - and archive them.
  4. Link each tool with the libraries it needs.

What is built again is decided as make would: an object is compiled when
its source or anything it included (clang's -MD list) is newer than it,
and a generated file when its .td files are newer. The compiles run side
by side, one per CPU of the host.
"""

import concurrent.futures
import fcntl
import os
import re
import shutil
import struct
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PROJECT = os.path.abspath(os.environ.get("LLVM_PROJECT") or os.path.join(ROOT, "ports", "llvm"))
LLVM = os.path.join(PROJECT, "llvm")
TAAJ = os.path.join(ROOT, "ports", "llvm", "taaj")
CLANG = os.path.join(PROJECT, "clang")
LLD = os.path.join(PROJECT, "lld")
LLDB = os.path.join(PROJECT, "lldb")
LIBC = os.path.join(PROJECT, "libc")
THIRD_PARTY = os.path.join(PROJECT, "third-party")
TBLGEN = os.environ.get("LLVM_TBLGEN", "llvm-tblgen")
CLANG_TBLGEN = os.environ.get("CLANG_TBLGEN", "clang-tblgen")
LLDB_TBLGEN = os.environ.get("LLDB_TBLGEN", "lldb-tblgen")
AR = os.environ.get("LLVM_AR", "llvm-ar")
# One a CPU, unless LLVM_JOBS says fewer: each of LLVM's compiles takes
# hundreds of MB, and beside a night test's machines 24 at once is more
# than 15 GB (TheJat-WSL, 2026-12-04).
JOBS = int(os.environ.get("LLVM_JOBS") or 0) or os.cpu_count() or 4

# The libraries are found by reading LLVM's CMakeLists.txt files (see
# Components below): what each is made of, which others it needs
# (LINK_COMPONENTS) and which TableGen output it includes (DEPENDS).
# A tool's own list is its LLVM_LINK_COMPONENTS.
#
# llvm-tblgen is the one tool CMake builds differently, by hand-written
# lines in utils/TableGen/CMakeLists.txt rather than components: since
# LLVM 19 its own sources are the backends, and the code they share is
# two OBJECT libraries (below), Basic and Common, added by
# $<TARGET_OBJECTS:...>.
TOOL_DIRECTORIES = {
    "llvm-tblgen": "utils/TableGen",
    "llvm-mc": "tools/llvm-mc",
    # The archiver (user-build-1): a build script making a C library -
    # crypto's - needs one, as make does for C.
    "llvm-ar": "tools/llvm-ar",
    # The C library's build (selfbuild-2): libc.a is the Rust half with
    # its soft-float helpers made local (llvm-objcopy) and only the
    # support members a C program can reach (tools/thin-archive.*,
    # which reads the symbols with llvm-nm).
    "llvm-objcopy": "tools/llvm-objcopy",
    "llvm-nm": "tools/llvm-nm",
    "llc": "tools/llc",
    "clang": "../clang/tools/driver",
    "lld": "../lld/tools/lld",
    "lldb": "../lldb/tools/driver",
}
# Libraries a tool's CMakeLists.txt names that are not in ports/llvm:
# lld's MinGW driver and its linkers for Apple and WebAssembly
# (TheTaaJ's lld.cpp offers the ELF linker, and lld-link, the COFF one:
# selfbuild-3, J97 - TheTaaJ links its own UEFI loaders, BOOTX64.EFI
# and BOOTAA64.EFI, as the host's lld-link does).
LEFT_OUT = {"lldmingw", "lldmacho", "lldwasm"}
EXTRA_LIBRARIES = {"llvm-tblgen": ["TableGenBasic", "TableGenCommon"]}

# Libraries CMake makes OBJECT libraries: their objects are linked
# into the tool one by one, not taken from an archive as needed. A
# TableGen backend registers itself ("-gen-vt", ...) from a constructor
# in its own file, and nothing refers to that file by name - from an
# archive, the linker would leave such a backend out (Basic has some).
OBJECT_LIBRARIES = {"TableGenBasic", "TableGenCommon"}

# The directories whose CMakeLists.txt declare libraries.
SCAN = ["lib", "utils/TableGen", "../clang/lib", "../lld/Common", "../lld/ELF", "../lld/COFF", "../lldb/source"]
# And those whose CMakeLists.txt hold only TableGen jobs (or a tool's:
# the lldb driver's options).
# llvm-objcopy's and llvm-nm's options are TableGen jobs of their own
# directories, as the lldb driver's.
SCAN_TABLEGEN = ["include", "../clang/include", "../lldb/tools/driver", "tools/llvm-objcopy", "tools/llvm-nm"]

# The targets built, and the parts of each that "AllTargets..." means.
# LLVM_TARGETS in the environment (CMake's LLVM_TARGETS_TO_BUILD, ";"
# between them) chooses them: the Makefile passes LLVM_PORT_TARGETS, the
# same list as the host's LLVM in use (K166: X86 and AArch64, or every
# Tier 1-3 CPU with host-tools' llvm-23.1.5-all).
TARGETS = [t for t in os.environ.get("LLVM_TARGETS", "X86;AArch64").split(";") if t]
# What CMake's variables hold here, for the lists that use them (a
# tool's LLVM_LINK_COMPONENTS starts with ${LLVM_TARGETS_TO_BUILD}).
CMAKE_VARIABLES = {"LLVM_TARGETS_TO_BUILD": TARGETS}
ALL_TARGETS = {
    "alltargetsasmparsers": "AsmParser",
    "alltargetscodegens": "CodeGen",
    "alltargetsdescs": "Desc",
    "alltargetsdisassemblers": "Disassembler",
    "alltargetsinfos": "Info",
    "alltargetsmcas": "TargetMCA",
}

# The keywords of add_llvm_component_library and its relations, which
# end the list of sources and begin another list.
KEYWORDS = {"ADDITIONAL_HEADER_DIRS", "ADDITIONAL_HEADERS", "LINK_LIBS", "DEPENDS", "LINK_COMPONENTS",
            "ADD_TO_COMPONENT", "COMPONENT_NAME", "DESTINATION", "EXPORT",
            # add_lldb_library's.
            "CLANG_LIBS", "ALLOWED_INTERNAL_DEPENDENCIES", "INSTALL_PREFIX"}
# Of those, the ones followed by one word only, after which the list
# of sources goes on (add_tablegen's DESTINATION dir EXPORT LLVM a.cpp).
SINGLE = {"COMPONENT_NAME", "DESTINATION", "EXPORT", "INSTALL_PREFIX"}
# And the ones that stand alone, saying something about the library
# without a list after them.
FLAGS = {"PARTIAL_SOURCES_INTENDED", "BUILDTREE_ONLY", "STATIC", "SHARED", "MODULE", "OBJECT", "EXCLUDE_FROM_ALL",
         "DISABLE_LLVM_LINK_LLVM_DYLIB", "SUPPORT_PLUGINS", "EXPORT_SYMBOLS", "NO_INSTALL_RPATH", "ENABLE_PLUGINS",
         # add_lldb_library's: PLUGIN marks one of LLDB's plugins.
         "PLUGIN", "FRAMEWORK", "NO_INTERNAL_DEPENDENCIES", "NO_PLUGIN_DEPENDENCIES"}

# The parts of BLAKE3 (a hash, in C) without assembly or SIMD: the
# portable code only.
BLAKE3 = ["BLAKE3/blake3.c", "BLAKE3/blake3_dispatch.c", "BLAKE3/blake3_portable.c"]
BLAKE3_FLAGS = ["-DBLAKE3_NO_AVX512", "-DBLAKE3_NO_AVX2", "-DBLAKE3_NO_SSE41", "-DBLAKE3_NO_SSE2",
                "-DBLAKE3_USE_NEON=0"]


# What CMake writes as a tool's main when it is GENERATE_DRIVER (the
# tool's own sources have a NAME_main instead), from
# llvm/cmake/modules/llvm-driver-template.cpp.in.
DRIVER_MAIN = """#include "llvm/Support/LLVMDriver.h"
#include "llvm/ADT/ArrayRef.h"
#include "llvm/Support/InitLLVM.h"

int @TOOL_NAME@_main(int argc, char **, const llvm::ToolContext &);

int main(int argc, char **argv) {
  llvm::InitLLVM X(argc, argv);
  return @TOOL_NAME@_main(argc, argv, {argv[0], nullptr, false});
}
"""


def clang_tblgen_file():
    """The clang-tblgen file itself, whose change means TableGen again."""
    return CLANG_TBLGEN if os.path.isabs(CLANG_TBLGEN) else (shutil.which(CLANG_TBLGEN) or CLANG_TBLGEN)


def fail(message):
    print("build-llvm: " + message, file=sys.stderr)
    sys.exit(1)


def cmake_calls(path):
    """The calls in a CMakeLists.txt, as (name, [arguments]), comments
    and quotes taken off. Enough of CMake's syntax for LLVM's lists."""
    with open(path) as f:
        text = f.read()
    text = re.sub(r"#[^\n]*", "", text)
    calls = []
    for match in re.finditer(r"([A-Za-z_][A-Za-z0-9_]*)\s*\(", text):
        depth, i = 1, match.end()
        while depth and i < len(text):
            depth += {"(": 1, ")": -1}.get(text[i], 0)
            i += 1
        body = text[match.end():i - 1]
        arguments = [a.replace('"', '') for a in body.split()]
        calls.append((match.group(1), arguments))
    return calls


def expanded(calls):
    """The calls with ${NAME} replaced by what set(NAME ...) said, for
    the lists LLVM keeps in variables (set(sources ...), and a tool's
    LLVM_LINK_COMPONENTS). A name never set is left out."""
    variables, result = {k: list(v) for k, v in CMAKE_VARIABLES.items()}, []
    for call, arguments in calls:
        words = []
        for a in arguments:
            m = re.fullmatch(r"\$\{(\w+)\}", a)
            words += variables.get(m.group(1), []) if m else [a]
        if call == "set" and words:
            variables[words[0]] = words[1:]
        result.append((call, words, dict(variables)))
    return result


def condition(words, values):
    """CMake's if(): whether `words` (the if's arguments, quotes taken
    off) hold, with `values` the variables that are set. Enough of it
    for LLDB's lists: NOT, AND, OR, parentheses, MATCHES, STREQUAL,
    IN_LIST, DEFINED, TARGET (no targets: false), and a variable or a
    constant on its own. A variable never set is false, as in CMake."""
    tokens = [t for w in words for t in re.split(r"([()])", w) if t]
    at = [0]

    def peek():
        return tokens[at[0]] if at[0] < len(tokens) else None

    def take():
        at[0] += 1
        return tokens[at[0] - 1]

    def value(word):
        # ${NAME} is NAME's value; a bare word is the variable of that
        # name if one is set, else the word itself.
        m = re.fullmatch(r"\$\{(\w+)\}", word)
        if m:
            found = values.get(m.group(1), "")
            return " ".join(found) if isinstance(found, list) else found
        if word in values:
            found = values[word]
            return " ".join(found) if isinstance(found, list) else found
        return word

    def true(word):
        if word.upper() in ("1", "ON", "YES", "TRUE", "Y"):
            return True
        if word.upper() in ("0", "OFF", "NO", "FALSE", "N", "IGNORE", "NOTFOUND", "") or word.endswith("-NOTFOUND"):
            return False
        found = values.get(word, "")
        return found not in ("", "0", "OFF", "NO", "FALSE", "N") and found != []

    def primary():
        word = take()
        if word == "(":
            result = either()
            if take() != ")":
                fail(f"if({' '.join(words)}): no closing parenthesis")
            return result
        if word == "NOT":
            return not primary()
        if word == "TARGET":
            take()
            return False
        if word == "DEFINED":
            return take() in values
        if peek() == "MATCHES":
            take()
            return re.search(value(take()), value(word)) is not None
        if peek() == "STREQUAL":
            take()
            return value(word) == value(take())
        if peek() == "IN_LIST":
            take()
            found = values.get(take(), [])
            return value(word) in (found if isinstance(found, list) else found.split(";"))
        if peek() in ("VERSION_LESS", "VERSION_GREATER", "VERSION_EQUAL", "LESS", "GREATER", "EQUAL"):
            fail(f"if({' '.join(words)}): {peek()} is not read here")
        return true(word)

    def both():
        result = primary()
        while peek() == "AND":
            take()
            right = primary()
            result = result and right
        return result

    def either():
        result = both()
        while peek() == "OR":
            take()
            right = both()
            result = result or right
        return result

    if not tokens:
        return False
    result = either()
    if peek() is not None:
        fail(f"if({' '.join(words)}): cannot read it from {peek()}")
    return result


def gathering(path):
    """Whether a CMakeLists.txt gathers a library's sources with a macro of
    its own (macro(NAME group) list(APPEND VAR ${ARGN}) ...): LLDB's Host,
    LLVM's DebugInfo/PDB and LogicalView. Those are read as CMake runs
    them (followed_calls): which files a macro gathers is decided by
    if()s around its calls (PDB's DIA, Windows' only; Host's OSes)."""
    with open(path) as f:
        return re.search(r"\blist\s*\(\s*APPEND\s+\w+\s+\$\{ARGN\}\s*\)", f.read()) is not None


def followed_calls(path, values):
    """The calls of a CMakeLists.txt as CMake runs them: of each
    if()/elseif()/else()/endif() only the branch whose condition holds,
    with `values` the variables set; each foreach(VAR items...) body once
    for each item, ${VAR} replaced (LLDB's ABI's, over the targets). Not
    the bodies of function() and macro(), which are definitions; but a
    call of a macro that appends its arguments to a list (gathering) is
    read as what it does, set(VAR ${VAR} files...). LLDB's files are all
    read so (lldb-config.txt's values), and LLVM's that gather (llvm-
    config.txt's): the other files of LLVM's are read as they always
    were, every call whatever the if()s."""
    return followed(cmake_calls(path), values, path, {})


def followed(calls, values, path, appending):
    found, stack, defining, at = [], [], None, 0
    while at < len(calls):
        call, arguments = calls[at]
        at += 1
        # A definition: only what a gathering macro appends to is kept,
        # (the list, how many of the call's words are its parameters).
        if call in ("function", "macro"):
            defining = (call, arguments[0] if arguments else "", len(arguments) - 1)
            continue
        if call in ("endfunction", "endmacro"):
            defining = None
            continue
        if defining:
            if (defining[0] == "macro" and call == "list" and len(arguments) == 3 and arguments[0] == "APPEND"
                    and arguments[2] == "${ARGN}"):
                appending[defining[1]] = (arguments[1], defining[2])
            continue
        # The stack: for each if() open, (whether a branch has been
        # taken, whether this one is running, whether the if() itself
        # is inside one that runs).
        running = all(entry[1] for entry in stack)
        if call == "foreach":
            depth, end = 1, at
            while end < len(calls) and depth:
                depth += {"foreach": 1, "endforeach": -1}.get(calls[end][0], 0)
                end += 1
            if depth or not arguments:
                fail(f"{path}: a foreach() is not closed, or names nothing")
            body, at = calls[at:end - 1], end
            if not running:
                continue
            def listed(name):
                value = values.get(name, [])
                return value if isinstance(value, list) else [v for v in value.split(";") if v]

            variable, words, items = arguments[0], arguments[1:], []
            if words[:1] == ["RANGE"]:
                fail(f"{path}: foreach({variable} RANGE ...) is not read here")
            # foreach(VAR IN LISTS a b ITEMS x y), or foreach(VAR x ${a}).
            kind = None if words[:1] != ["IN"] else "ITEMS"
            for word in (words[1:] if kind else words):
                if kind and word in ("LISTS", "ITEMS"):
                    kind = word
                    continue
                m = re.fullmatch(r"\$\{(\w+)\}", word)
                if kind == "LISTS":
                    items += listed(word)
                elif m:
                    items += listed(m.group(1))
                else:
                    items.append(word)
            for item in items:
                found += followed([(c, [a.replace("${" + variable + "}", item) for a in words]) for c, words in body],
                                  values, path, appending)
            continue
        if call == "if":
            holds = running and condition(arguments, values)
            stack.append([holds, holds, running])
            continue
        if call == "elseif":
            entry = stack[-1]
            holds = entry[2] and not entry[0] and condition(arguments, values)
            entry[0], entry[1] = entry[0] or holds, holds
            continue
        if call == "else":
            entry = stack[-1]
            entry[1] = entry[2] and not entry[0]
            entry[0] = True
            continue
        if call == "endif":
            stack.pop()
            continue
        if not running:
            continue
        if call in appending:
            variable, parameters = appending[call]
            found.append(("set", [variable, "${" + variable + "}", *arguments[parameters:]]))
            continue
        found.append((call, arguments))
    if stack or defining:
        fail(f"{path}: an if(), function() or macro() is not closed")
    return found


def sections(arguments):
    """add_llvm_component_library's arguments by keyword: the files
    before any keyword under "", then each keyword's words."""
    found, current, single = {"": []}, "", False
    for a in arguments:
        if a in FLAGS:
            continue
        if a in KEYWORDS:
            current, single = a, a in SINGLE
            found.setdefault(a, [])
        else:
            found.setdefault(current, []).append(a)
            if single:
                current, single = "", False
    return found


def files(directory, words):
    return [os.path.join(directory, w) for w in words if re.search(r"\.(cpp|c)$", w) and "$" not in w]


class Component:
    def __init__(self, name, directory, sources, links, depends, group):
        self.name, self.directory, self.sources = name, directory, sources
        self.links, self.depends, self.group = links, depends, group


class Components:
    """Every library under SCAN, by component name (lower case: CMake's
    names for components are not case-sensitive), and every TableGen
    target (intrinsics_gen, X86CommonTableGen, ...) by the directory
    whose tablegen() lines it runs."""

    def __init__(self, lldb=False):
        """`lldb`: LLDB's directories too - only when lldb is built: rustc's
        llvm-project (LLVM_PROJECT) has the whole of LLDB, not the port's
        part, and its lists ask what lldb-config.txt does not say."""
        self.by_name, self.tablegen = {}, {}
        # LLDB's plugins (add_lldb_library's PLUGIN), in the order read,
        # and the TableGen targets a tool waits for (add_dependencies(lldb
        # LLDBOptionsTableGen)).
        self.plugins, self.tool_depends = [], {}
        self.lldb_values = dict(CMAKE_VARIABLES, **read_values("lldb-config.txt"))
        self.llvm_values = dict(CMAKE_VARIABLES, **read_values())
        for top in SCAN + SCAN_TABLEGEN:
            if top.startswith("../lldb/") and not lldb:
                continue
            if not os.path.isdir(os.path.join(LLVM, top)):
                continue  # Clang or lld not in this llvm-project
            for here, directories, names in os.walk(os.path.join(LLVM, top)):
                directories.sort()
                if "CMakeLists.txt" in names:
                    self.read(os.path.relpath(here, LLVM))
        # liblldb links every plugin (CMake's ${LLDB_ALL_PLUGINS}): the
        # ones here are those tools/import-llvm.sh brought in, in the order
        # CMake adds them, which is the order LLDB initializes them in
        # (Plugins.def).
        if "liblldb" in self.by_name:
            order = self.lldb_order("../lldb/source/Plugins")
            unvisited = [p for p in self.plugins if self.by_name[p.lower()].directory not in order]
            if unvisited:
                fail(f"LLDB's plugins {unvisited}: no add_subdirectory() reaches them")
            self.plugins.sort(key=lambda name: order.index(self.by_name[name.lower()].directory))
            self.by_name["liblldb"].links += self.plugins

    def lldb_order(self, top):
        """The directories under `top` in the order CMake visits them: its
        add_subdirectory() calls, if()s followed, of those that are here.
        (ABI's are those of the targets built, by its foreach.)"""
        order = []

        def visit(directory):
            order.append(directory)
            path = os.path.join(LLVM, directory, "CMakeLists.txt")
            if not os.path.exists(path):
                return
            subdirectories = []
            for call, arguments in followed_calls(path, self.lldb_values):
                if call != "add_subdirectory" or not arguments:
                    continue
                subdirectories.append(arguments[0])
            for name in dict.fromkeys(subdirectories):
                if os.path.isdir(os.path.join(LLVM, directory, name)):
                    visit(os.path.normpath(os.path.join(directory, name)))
        visit(top)
        return order

    def read(self, directory):
        path = os.path.join(LLVM, directory, "CMakeLists.txt")
        if directory.startswith("../lldb/"):
            calls = expanded(followed_calls(path, self.lldb_values))
        elif gathering(path):
            calls = expanded(followed_calls(path, self.llvm_values))
        else:
            calls = expanded(cmake_calls(path))
        for call, words, variables in calls:
            if call == "add_public_tablegen_target" and words:
                self.tablegen[words[0]] = directory
            # A library's TableGen output named by add_dependencies, not
            # in its DEPENDS: the ToolDrivers' Options.inc (llvm-ar's,
            # add_dependencies(LLVMLibDriver LibOptionsTableGen)).
            if call == "add_dependencies" and len(words) > 1:
                key = (words[0][4:] if words[0].startswith("LLVM") else words[0]).lower()
                if key in self.by_name:
                    library = self.by_name[key]
                    library.depends = library.depends + [w for w in words[1:] if w in self.tablegen and w not in library.depends]
                elif words[0] in TOOL_DIRECTORIES:
                    self.tool_depends.setdefault(words[0], []).extend(w for w in words[1:] if w in self.tablegen)
                continue
            # LLDB's: add_lldb_library(lldbCore [PLUGIN] files... LINK_LIBS
            # lldbHost ... CLANG_LIBS clangAST ... LINK_COMPONENTS Support
            # ...). Of LINK_LIBS only LLDB's own libraries (the rest are the
            # system's, or variables set under conditions not followed).
            if call == "add_lldb_library" and words:
                parts = sections(words[1:])
                links = [w for w in parts.get("LINK_LIBS", []) if w.startswith("lldb") or w == "liblldb"]
                links += parts.get("CLANG_LIBS", []) + parts.get("LINK_COMPONENTS", [])
                self.by_name[words[0].lower()] = Component(words[0], directory, files(directory, parts[""]), links,
                                                           parts.get("DEPENDS", []), None)
                if "PLUGIN" in words[1:]:
                    self.plugins.append(words[0])
                continue
            # Clang's libraries: add_clang_library(clangAST files...
            # LINK_LIBS clangBasic ...), with the parts of LLVM they
            # need in LLVM_LINK_COMPONENTS, set just before. A library
            # may name more of Clang's in clang_target_link_libraries.
            if call == "add_clang_library" and words:
                parts = sections(words[1:])
                # Of LINK_LIBS only Clang's own libraries: the rest are
                # the system's (Windows' "version", set under if(WIN32),
                # which this reading of CMake does not follow).
                links = [w for w in parts.get("LINK_LIBS", []) if w.startswith("clang")]
                links += variables.get("LLVM_LINK_COMPONENTS", [])
                library = Component(words[0], directory, files(directory, parts[""]), links,
                                    parts.get("DEPENDS", []), None)
                self.by_name[words[0].lower()] = library
                continue
            # lld's: add_lld_library(lldELF files... LINK_COMPONENTS ...
            # LINK_LIBS lldCommon ...), LLVM's parts named in the call.
            if call == "add_lld_library" and words:
                parts = sections(words[1:])
                links = [w for w in parts.get("LINK_LIBS", []) if w.startswith("lld")]
                links += parts.get("LINK_COMPONENTS", [])
                self.by_name[words[0].lower()] = Component(words[0], directory, files(directory, parts[""]), links,
                                                           parts.get("DEPENDS", []), None)
                continue
            if call == "clang_target_link_libraries" and words and words[0].lower() in self.by_name:
                self.by_name[words[0].lower()].links += [w for w in words[1:] if w.startswith("clang")]
                continue
            if call not in ("add_llvm_component_library", "add_llvm_library", "add_llvm_target") or not words:
                continue
            name = words[0]
            if call == "add_llvm_target":
                name = "LLVM" + name
            parts = sections(words[1:])
            component = (parts.get("COMPONENT_NAME") or [name[4:] if name.startswith("LLVM") else name])[0]
            group = (parts.get("ADD_TO_COMPONENT") or [None])[0]
            links = parts.get("LINK_COMPONENTS", [])
            # add_llvm_library (TableGen's) takes LLVM's parts from the
            # variable too, as a tool does.
            if call == "add_llvm_library":
                links = links + variables.get("LLVM_LINK_COMPONENTS", [])
            library = Component(component, directory, files(directory, parts[""]),
                                links, parts.get("DEPENDS", []), group)
            # Known by its component name (Scalar) and its library's
            # name without "LLVM" (ScalarOpts): tools use both.
            self.by_name[component.lower()] = library
            self.by_name[(name[4:] if name.startswith("LLVM") else name).lower()] = library

    def expand(self, name):
        """The libraries a LINK_COMPONENTS word means."""
        key = name.lower()
        if key in ALL_TARGETS:
            return [t + ALL_TARGETS[key] for t in TARGETS if (t + ALL_TARGETS[key]).lower() in self.by_name]
        if key in [t.lower() for t in TARGETS]:
            return sorted({c.name for c in self.by_name.values() if c.group and c.group.lower() == key})
        if key in self.by_name:
            return [self.by_name[key].name]
        fail(f"no library or group called {name}")

    def closure(self, names):
        """`names` and everything they need, each once, those needed by
        others after them (the order a linker reads archives in)."""
        order, seen = [], set()

        def visit(name):
            for library in self.expand(name):
                library = self.by_name[library.lower()].name
                if library.lower() in seen:
                    continue
                seen.add(library.lower())
                for needed in self.by_name[library.lower()].links:
                    visit(needed)
                order.insert(0, library)
        for name in names:
            visit(name)
        return order

    def tablegen_directories(self, library):
        """The directories whose tablegen() output `library` includes:
        those its DEPENDS names, the intrinsics (which every library of
        LLVM may include), and the target's own when it is a part of a
        target (CMake adds a target's TableGen to everything beneath)."""
        component = self.by_name[library.lower()]
        found = [self.tablegen["intrinsics_gen"]]
        found += [self.tablegen[d] for d in component.depends if d in self.tablegen]
        m = re.match(r"(lib/Target/\w+)", component.directory)
        if m and m.group(1) in self.tablegen.values():
            found.append(m.group(1))
        return list(dict.fromkeys(found))


def tool_of(directory, name):
    """A tool's sources and LLVM_LINK_COMPONENTS, from its CMakeLists.txt."""
    found = None
    for call, words, variables in expanded(cmake_calls(os.path.join(LLVM, directory, "CMakeLists.txt"))):
        if call in ("add_llvm_tool", "add_tablegen", "add_clang_tool", "add_lld_tool") and words and words[0] == name:
            found = files(directory, sections(words[1:])[""]), list(variables.get("LLVM_LINK_COMPONENTS", []))
        # LLDB's: add_lldb_tool(lldb files... LINK_COMPONENTS ... LINK_LIBS
        # liblldb lldbHost ...), everything in the call.
        elif call == "add_lldb_tool" and words and words[0] == name:
            parts = sections(words[1:])
            found = (files(directory, parts[""]),
                     parts.get("LINK_COMPONENTS", []) + [w for w in parts.get("LINK_LIBS", [])
                                                        if w.startswith("lldb") or w == "liblldb"])
        # Clang's and lld's tools name their own libraries apart
        # (clangBasic, lldELF, ...).
        elif call == "clang_target_link_libraries" and found and words and words[0] == name:
            found[1].extend(w for w in words[1:] if w.startswith("clang"))
        elif call == "lld_target_link_libraries" and found and words and words[0] == name:
            found[1].extend(w for w in words[1:] if w.startswith("lld") and w.lower() not in LEFT_OUT)
    if not found:
        fail(f"no {name} in {directory}/CMakeLists.txt")
    return found


def tool_depends_of(directory, name):
    """The targets named after DEPENDS in a tool's add_llvm_tool:
    llvm-objcopy's options (ObjcopyOptsTableGen, ...), intrinsics_gen."""
    for call, words, _ in expanded(cmake_calls(os.path.join(LLVM, directory, "CMakeLists.txt"))):
        if call == "add_llvm_tool" and words and words[0] == name:
            return sections(words[1:]).get("DEPENDS", [])
    return []


def tablegen_jobs(directory):
    """The tablegen(LLVM out.inc flags...) lines of a directory, as
    (td file, output, flags)."""
    jobs, definitions = [], None
    for call, arguments in cmake_calls(os.path.join(LLVM, directory, "CMakeLists.txt")):
        if call == "set" and arguments and arguments[0] == "LLVM_TARGET_DEFINITIONS":
            definitions = arguments[1].replace("${PROJECT_SOURCE_DIR}", LLVM)
            if not os.path.isabs(definitions):
                definitions = os.path.join(LLVM, directory, definitions)
        elif call == "tablegen" and arguments and arguments[0] == "LLVM":
            # Since 19 a job may name directories to search after
            # EXTRA_INCLUDES (the TargetParser's, a target's).
            flags = [a.replace("${PROJECT_SOURCE_DIR}", LLVM) for a in arguments[2:]]
            if "EXTRA_INCLUDES" in flags:
                at = flags.index("EXTRA_INCLUDES")
                flags = flags[:at] + [w for d in flags[at + 1:] for w in ("-I", d)]
            jobs.append((definitions, arguments[1], flags))
    return jobs


def clang_tablegen_jobs(directory):
    """The TableGen jobs of one of Clang's directories, as (td file,
    output, flags), for clang-tblgen. Clang writes them three ways:
    clang_tablegen(out.inc -gen-... SOURCE x.td TARGET Name), the macro
    clang_diag_gen(Component) for each part's diagnostics (read from the
    file: since 21 it writes four files for each), and in
    lib/Headers clang_generate_header(-gen-... x.td out.h) for the
    headers made from .td files (arm_neon.h, ...). The definitions of
    the macro and the function themselves are not jobs: their output
    is a variable."""
    here = os.path.join(LLVM, directory)

    def word(w):
        return w.replace("${CMAKE_CURRENT_SOURCE_DIR}", here).replace("${CLANG_SOURCE_DIR}", CLANG)

    path = os.path.join(here, "CMakeLists.txt")
    # The macros the file defines (clang_diag_gen): their parameters and
    # the calls in their bodies, which a call of the macro runs with the
    # parameters replaced.
    with open(path) as f:
        text = re.sub(r"#[^\n]*", "", f.read())
    macros = {}
    for m in re.finditer(r"macro\((\w+)((?:\s+\w+)*)\)(.*?)endmacro", text, re.S):
        macros[m.group(1)] = (m.group(2).split(), m.group(3))

    def calls_of(text):
        found = []
        for match in re.finditer(r"([A-Za-z_][A-Za-z0-9_]*)\s*\(", text):
            depth, i = 1, match.end()
            while depth and i < len(text):
                depth += {"(": 1, ")": -1}.get(text[i], 0)
                i += 1
            found.append((match.group(1), [a.replace('"', '') for a in text[match.end():i - 1].split()]))
        return found

    calls = []
    for call, arguments in cmake_calls(path):
        if call in macros and call not in ("macro", "endmacro"):
            parameters, body = macros[call]
            for name, value in zip(parameters, arguments):
                body = body.replace("${" + name + "}", value)
            calls += calls_of(body)
        else:
            calls.append((call, arguments))

    jobs = []
    for call, arguments in calls:
        if call == "clang_tablegen" and arguments and "$" not in arguments[0]:
            output, rest = arguments[0], [word(a) for a in arguments[1:]]
            flags = rest[:rest.index("SOURCE")]
            td = rest[rest.index("SOURCE") + 1]
            # EXTRA_INCLUDES dir...: more to search (since 19).
            if "EXTRA_INCLUDES" in flags:
                at = flags.index("EXTRA_INCLUDES")
                flags = flags[:at] + [w for d in flags[at + 1:] for w in ("-I", os.path.normpath(d))]
            jobs.append((os.path.normpath(os.path.join(here, td)), output, flags))
        elif call == "clang_generate_header" and len(arguments) == 3 and "$" not in arguments[2]:
            basic = os.path.join(CLANG, "include", "clang", "Basic")
            jobs.append((os.path.join(basic, arguments[1]), arguments[2], [arguments[0], "-I", basic]))
    return jobs


def lldb_tablegen_jobs(directory):
    """The lldb_tablegen(out.inc -gen-... SOURCE x.td TARGET Name) jobs of
    one of LLDB's directories, as (td file, output, flags), for
    lldb-tblgen. Not -dump-json's: those write the documentation's
    JSON, which nothing compiled includes."""
    jobs = []
    for call, arguments in cmake_calls(os.path.join(LLVM, directory, "CMakeLists.txt")):
        if call != "lldb_tablegen" or not arguments or "SOURCE" not in arguments:
            continue
        flags = arguments[1:arguments.index("SOURCE")]
        if "-dump-json" in flags:
            continue
        td = arguments[arguments.index("SOURCE") + 1]
        jobs.append((os.path.normpath(os.path.join(LLVM, directory, td)), arguments[0], flags))
    return jobs


def configure(template, output, values):
    """CMake's configure_file: #cmakedefine and #cmakedefine01 lines,
    ${NAME} and @NAME@."""
    def value(name):
        return values.get(name, "")

    lines = []
    with open(template) as f:
        for line in f:
            m = re.match(r"#cmakedefine01\s+(\w+)", line)
            if m:
                on = value(m.group(1)) not in ("", "0", "OFF", "FALSE")
                lines.append(f"#define {m.group(1)} {1 if on else 0}\n")
                continue
            m = re.match(r"#cmakedefine\s+(\w+)(.*)", line)
            if m:
                if value(m.group(1)) in ("", "0", "OFF", "FALSE"):
                    lines.append(f"/* #undef {m.group(1)} */\n")
                    continue
                line = f"#define {m.group(1)}{m.group(2)}\n"
            line = re.sub(r"\$\{(\w+)\}", lambda m: value(m.group(1)), line)
            line = re.sub(r"@(\w+)@", lambda m: value(m.group(1)), line)
            lines.append(line)
    write_if_changed(output, "".join(lines))


def write_if_changed(path, text):
    """Writes only what differs, so that what includes it is not
    compiled again for nothing."""
    os.makedirs(os.path.dirname(path), exist_ok=True)
    if os.path.exists(path):
        with open(path) as f:
            if f.read() == text:
                return
    with open(path, "w") as f:
        f.write(text)


def read_values(name="llvm-config.txt"):
    values = {}
    with open(os.path.join(TAAJ, name)) as f:
        for line in f:
            line = line.strip()
            if line and not line.startswith("#"):
                name, _, value = line.partition("=")
                values[name.strip()] = value.strip()
    return values


def newer(target, sources):
    """Is any of `sources` newer than `target` (or `target` missing)?"""
    if not os.path.exists(target):
        return True
    when = os.path.getmtime(target)
    return any(not os.path.exists(s) or os.path.getmtime(s) > when for s in sources)


def dependencies(depfile):
    """The files a compile read, from clang's -MD output."""
    try:
        with open(depfile) as f:
            text = f.read().replace("\\\n", " ")
    except FileNotFoundError:
        return None
    return text.split(":", 1)[1].split() if ":" in text else None


# The stack LLVM's tools are given: 8 MiB, what Clang asks of Linux
# (its parser and code generator recurse as deep as the program they
# read). The kernel gives 64 KiB to a program that does not ask.
STACK = 8 << 20


def set_stack(path, size):
    """Writes `size` into the program's PT_GNU_STACK header, where the
    kernel looks for the stack a program wants. lld writes the header
    (user/cxx.ld names it) but, with the program headers listed in a
    linker script, leaves its size 0 whatever -z stack-size says."""
    with open(path, "r+b") as f:
        header = f.read(64)
        offset, = struct.unpack_from("<Q", header, 32)
        size_of, count = struct.unpack_from("<HH", header, 54)
        for n in range(count):
            f.seek(offset + n * size_of)
            kind, = struct.unpack("<I", f.read(4))
            if kind == 0x6474E551:  # PT_GNU_STACK
                f.seek(offset + n * size_of + 40)  # p_memsz
                f.write(struct.pack("<Q", size))
                return
    fail(f"{path} has no PT_GNU_STACK header to write its stack size in")


def run(command):
    result = subprocess.run(command, capture_output=True, text=True)
    return result.returncode, result.stdout + result.stderr


def main():
    if len(sys.argv) < 6:
        fail("usage: build-llvm.py ARCH OUT CXXFLAGS CFLAGS TOOL...")
    arch, out, cxxflags, cflags = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3].split(), sys.argv[4].split()
    tools = [name for name in sys.argv[5:] if not name.startswith("lib:")]
    only_libraries = [name[4:] for name in sys.argv[5:] if name.startswith("lib:")]
    if arch not in ("x86_64", "aarch64"):
        fail("no such CPU: " + arch)
    for name in tools:
        if name not in TOOL_DIRECTORIES:
            fail("no such tool: " + name)
    # LLDB is made of Clang's libraries, compiled with the include path a
    # build of clang has; and an object compiled with another path is
    # compiled again. So it is built only with clang, and lld, as llvm64
    # builds them (the Makefile's LLVM_TOOLS), in the same OUT.
    if "lldb" in tools and not {"clang", "lld"} <= set(tools):
        fail("lldb is built with clang and lld (the same include path for LLVM's libraries): name them too")
    keep_going = os.environ.get("KEEP_GOING") == "1"
    gen = os.path.join(out, "gen")

    # One LLVM build at a time among the trees beside each other
    # (build/llvm/x86_64 and x86_64-jit, k230-llvmpipe-1): `make -j`
    # with llvm64 and llvm-jit64 would otherwise run two builds of
    # LLVM_JOBS compiles each, twice the memory. Held until this one ends.
    os.makedirs(os.path.dirname(out), exist_ok=True)
    lock = open(os.path.join(os.path.dirname(out), ".build-llvm.lock"), "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        print(f"  LLVM    waiting for another LLVM build beside {out} to end", flush=True)
        fcntl.flock(lock, fcntl.LOCK_EX)

    # 1. The configured headers.
    values = read_values()
    if os.environ.get("LLVM_ENABLE_THREADS"):
        values["LLVM_ENABLE_THREADS"] = os.environ["LLVM_ENABLE_THREADS"]
    suffix = os.environ.get("LLVM_VERSION_SUFFIX", "")
    if suffix:
        for name in ("PACKAGE_VERSION", "PACKAGE_STRING"):
            values[name] += suffix
    values["LLVM_HOST_TRIPLE"] = f"{arch}-unknown-taaj"
    values["LLVM_DEFAULT_TARGET_TRIPLE"] = f"{arch}-unknown-taaj"
    values["LLVM_NATIVE_ARCH"] = "X86" if arch == "x86_64" else "AArch64"
    # LLVM_NATIVE_TARGET=1 (k230-llvmpipe-1): the target LLVM runs on is
    # the one it compiles for, as CMake says on a native build - so that
    # InitializeNativeTarget() (LLVMInitializeNativeTarget, which Mesa's
    # gallivm and every JIT call) knows which target to set up; without
    # the six names it sets up none ("no targets are registered"). Only
    # for a tree whose code runs where it is made (make llvm-jit64): the
    # cross tools and rustc name their targets themselves, and the
    # header's change would compile all of LLVM again.
    if os.environ.get("LLVM_NATIVE_TARGET") == "1":
        for name in ("TARGET", "TARGETINFO", "TARGETMC", "ASMPRINTER", "ASMPARSER", "DISASSEMBLER"):
            values["LLVM_NATIVE_" + name] = "1"
    config = os.path.join(LLVM, "include", "llvm", "Config")
    for name in ("config.h", "llvm-config.h", "abi-breaking.h", "Targets.h"):
        configure(os.path.join(config, name + ".cmake"), os.path.join(gen, "include/llvm/Config", name), values)
    targets = TARGETS
    for kind, macro, enum in (("Targets", "TARGET", "TARGETS"), ("AsmPrinters", "ASM_PRINTER", "ASM_PRINTERS"),
                              ("AsmParsers", "ASM_PARSER", "ASM_PARSERS"),
                              ("Disassemblers", "DISASSEMBLER", "DISASSEMBLERS"),
                              ("TargetMCAs", "TARGETMCA", "TARGETMCAS"), ("TargetExegesis", "EXEGESIS", "EXEGESIS")):
        values[f"LLVM_ENUM_{enum}"] = "".join(f"LLVM_{macro}({t})\n" for t in targets)
        configure(os.path.join(config, kind + ".def.in"), os.path.join(gen, "include/llvm/Config", kind + ".def"),
                  values)
    # As llvm/cmake/modules/GenerateVersionFromVCS.cmake writes it.
    revision, repository = os.environ.get("LLVM_REVISION", ""), os.environ.get("LLVM_REPOSITORY", "")
    write_if_changed(os.path.join(gen, "include/llvm/Support/VCSRevision.h"),
                     (f'#define LLVM_REVISION R"({revision})"\n' if revision else "#undef LLVM_REVISION\n")
                     + (f'#define LLVM_REPOSITORY R"({repository})"\n' if repository else "#undef LLVM_REPOSITORY\n"))
    # The instrumentor's runtime helper, a header pasted into a string
    # (since 23: include/llvm/CMakeLists.txt reads it, configure_file
    # puts it in).
    ipo = os.path.join(LLVM, "include", "llvm", "Transforms", "IPO")
    with open(os.path.join(ipo, "InstrumentorRuntimeHelper.h")) as f:
        configure(os.path.join(ipo, "InstrumentorVariables.inc.in"),
                  os.path.join(gen, "include/llvm/Transforms/IPO/InstrumentorVariables.inc"),
                  {"LLVM_INSTRUMENTOR_RUNTIME_HELPER": f.read()})
    # The extensions linked into LLVM's tools (Polly, ...): none.
    write_if_changed(os.path.join(gen, "include/llvm/Support/Extension.def"),
                     "//extension handlers\n#undef HANDLE_EXTENSION\n")

    # 2. TableGen, for the libraries the tools need.
    components = Components(lldb="lldb" in tools)
    wanted = {}
    needed = []
    tool_tablegen = []
    for name in tools:
        sources, links = tool_of(TOOL_DIRECTORIES[name], name)
        libraries = components.closure(links + EXTRA_LIBRARIES.get(name, []))
        wanted[name] = (sources, libraries)
        needed += [library for library in libraries if library not in needed]
        # The TableGen a tool's own sources include (lldb's Options.inc;
        # llvm-objcopy's and llvm-nm's, named in add_llvm_tool's DEPENDS).
        for target in components.tool_depends.get(name, []) + tool_depends_of(TOOL_DIRECTORIES[name], name):
            if target in components.tablegen and target != "intrinsics_gen" \
                    and components.tablegen[target] not in tool_tablegen:
                tool_tablegen.append(components.tablegen[target])
    for name in only_libraries:
        if name.lower() not in components.by_name:
            fail("no such library: " + name)
        needed += [library for library in components.closure([name]) if library not in needed]
    directories = [components.tablegen["intrinsics_gen"]]
    for library in needed:
        directories += [d for d in components.tablegen_directories(library) if d not in directories]
    directories += [d for d in tool_tablegen if d not in directories]
    for directory in directories:
        for td, output, flags in tablegen_jobs(directory):
            target = os.path.join(gen, directory, output)
            depfile = target + ".d"
            deps = dependencies(depfile) or [td]
            if not newer(target, deps):
                continue
            print(f"  TBLGEN  {directory}/{output}")
            os.makedirs(os.path.dirname(target), exist_ok=True)
            command = [TBLGEN, *flags, "-I", os.path.join(LLVM, directory), "-I", os.path.dirname(td),
                       "-I", os.path.join(LLVM, "include"), "-I", os.path.join(LLVM, "lib/Target"),
                       td, "-o", target, "-d", depfile]
            code, text = run(command)
            if code:
                fail(f"llvm-tblgen failed on {output}:\n{text}")

    # 2b. Clang's: its configured headers, and its TableGen jobs, run
    # with clang-tblgen. What Clang generates goes in OUT/clang, as
    # CMake's build tree has it in tools/clang.
    clang_gen = os.path.join(out, "clang")
    clang_directories = []
    if "clang" in tools:  # (and so for lldb, which is built with it)
        clang_values = read_values("clang-config.txt")
        configure(os.path.join(CLANG, "include/clang/Basic/Version.inc.in"),
                  os.path.join(clang_gen, "include/clang/Basic/Version.inc"), clang_values)
        configure(os.path.join(CLANG, "include/clang/Config/config.h.cmake"),
                  os.path.join(clang_gen, "include/clang/Config/config.h"), clang_values)
        # Where the sources came from, which CMake asks git: a release
        # tarball has no history, and the version says enough.
        write_if_changed(os.path.join(clang_gen, "lib/Basic/VCSVersion.inc"), "")
        for top in ("include", "lib"):
            for here, _, names in sorted(os.walk(os.path.join(CLANG, top))):
                if "CMakeLists.txt" not in names:
                    continue
                directory = os.path.relpath(here, CLANG)
                # CIR's (MLIR's) jobs: CMake visits them only with
                # CLANG_ENABLE_CIR, which is off (clang-config.txt).
                if "/CIR" in "/" + directory:
                    continue
                jobs = clang_tablegen_jobs(os.path.relpath(here, LLVM))
                if jobs:
                    clang_directories.append(directory)
                for td, output, flags in jobs:
                    target = os.path.join(clang_gen, directory, output)
                    depfile = target + ".d"
                    deps = dependencies(depfile) or [td]
                    if not newer(target, deps + [clang_tblgen_file()]):
                        continue
                    print(f"  TBLGEN  clang/{directory}/{output}")
                    os.makedirs(os.path.dirname(target), exist_ok=True)
                    command = [CLANG_TBLGEN, *flags, "-I", here, "-I", os.path.dirname(td),
                               "-I", os.path.join(CLANG, "include"), "-I", os.path.join(LLVM, "include"),
                               td, "-o", target, "-d", depfile]
                    code, text = run(command)
                    if code:
                        fail(f"clang-tblgen failed on {output}:\n{text}")

    # 2c. lld's configured headers: its version, and where it came from
    # (as Clang's). Its TableGen jobs, each linker's options (ELF's and
    # COFF's, both an Options.inc, each searched by its own directory's
    # files only: see 3.), are LLVM's kind, run above. What lld
    # generates goes in OUT/lld.
    lld_gen = os.path.join(out, "lld")
    if "lld" in tools:
        configure(os.path.join(LLD, "include/lld/Common/Version.inc.in"),
                  os.path.join(lld_gen, "include/lld/Common/Version.inc"), {"LLD_VERSION": values["PACKAGE_VERSION"]})
        write_if_changed(os.path.join(lld_gen, "Common/VCSVersion.inc"), "")

    # 2d. LLDB's (K262): its configured headers (Host/Config.h, the
    # version), Plugins.def (the plugins it initializes, as
    # source/Plugins/CMakeLists.txt writes it: ProcessGDBRemote last),
    # the API's SBLanguages.h (written by its Python script from LLVM's
    # Dwarf.def), and each library's lldb_tablegen jobs, run with the
    # host's lldb-tblgen. What LLDB generates goes in OUT/lldb, as
    # CMake's build tree has it in tools/lldb.
    lldb_gen = os.path.join(out, "lldb")
    if "lldb" in tools:
        lldb_values = read_values("lldb-config.txt")
        configure(os.path.join(LLDB, "include/lldb/Host/Config.h.cmake"),
                  os.path.join(lldb_gen, "include/lldb/Host/Config.h"), lldb_values)
        configure(os.path.join(LLDB, "include/lldb/Version/Version.inc.in"),
                  os.path.join(lldb_gen, "include/lldb/Version/Version.inc"), lldb_values)
        # Where the sources came from, which CMake asks git: as Clang's.
        write_if_changed(os.path.join(lldb_gen, "source/Version/VCSVersion.inc"), "")
        # The directories scripts are loaded from without asking
        # (LLDB_SAFE_AUTO_LOAD_PATHS): none, and there is no scripting.
        configure(os.path.join(LLDB, "source/Core/SafeAutoloadPaths.inc.in"),
                  os.path.join(lldb_gen, "source/Core/SafeAutoloadPaths.inc"), {"SAFE_PATH_ENTRIES": ""})
        plugins = [p[len("lldbPlugin"):] for p in components.plugins]
        configure(os.path.join(LLDB, "source/Plugins/Plugins.def.in"),
                  os.path.join(lldb_gen, "source/Plugins/Plugins.def"),
                  {"LLDB_ENUM_PLUGINS": "".join(f"LLDB_SCRIPT_PLUGIN({p})\n" if p.startswith("ScriptInterpreter")
                                                else f"LLDB_PLUGIN({p})\n"
                                                for p in plugins if p != "ProcessGDBRemote"),
                   "LLDB_PROCESS_WINDOWS_PLUGIN": "",
                   "LLDB_PROCESS_GDB_PLUGIN": "LLDB_PLUGIN(ProcessGDBRemote)\n" if "ProcessGDBRemote" in plugins else ""})
        languages = os.path.join(lldb_gen, "include/lldb/API/SBLanguages.h")
        script = os.path.join(LLDB, "scripts/generate-sbapi-dwarf-enum.py")
        dwarf = os.path.join(LLVM, "include/llvm/BinaryFormat/Dwarf.def")
        if newer(languages, [script, dwarf]):
            os.makedirs(os.path.dirname(languages), exist_ok=True)
            code, text = run([sys.executable, script, dwarf, "-o", languages])
            if code:
                fail(f"SBLanguages.h was not written:\n{text}")
        lldb_tblgen_file = LLDB_TBLGEN if os.path.isabs(LLDB_TBLGEN) else (shutil.which(LLDB_TBLGEN) or LLDB_TBLGEN)
        for library in needed:
            directory = components.by_name[library.lower()].directory
            if not directory.startswith("../lldb/"):
                continue
            here = os.path.join(LLVM, directory)
            for td, output, flags in lldb_tablegen_jobs(directory):
                target = os.path.join(out, os.path.normpath(directory[3:]), output)
                depfile = target + ".d"
                deps = dependencies(depfile) or [td]
                if not newer(target, deps + [lldb_tblgen_file]):
                    continue
                print(f"  TBLGEN  {os.path.normpath(directory[3:])}/{output}")
                os.makedirs(os.path.dirname(target), exist_ok=True)
                command = [LLDB_TBLGEN, *flags, "-I", here, "-I", os.path.dirname(td),
                           "-I", os.path.join(LLDB, "include"), "-I", os.path.join(LLVM, "include"),
                           td, "-o", target, "-d", depfile]
                code, text = run(command)
                if code:
                    fail(f"lldb-tblgen failed on {output}:\n{text}")

    # 3. The libraries. Every generated directory is searched by every
    # compile, as CMake's include path does for a target's files.
    # LLVM's, that is: Clang's and lld's ("../...") are searched only by
    # their own directory's files, since two of them write an
    # Options.inc (Clang's driver, lld's ELF and COFF linkers). Clang names its
    # own by path: "clang/Driver/Options.inc". So are LLVM's that write
    # a file another does too: the ToolDrivers' llvm-lib and
    # llvm-dlltool (llvm-ar's), each an Options.inc.
    # A tool's own (llvm-objcopy's ObjcopyOpts.inc, llvm-nm's Opts.inc)
    # is searched only by that tool's files, as CMake's
    # CMAKE_CURRENT_BINARY_DIR: on the common path it would change every
    # compile's command, and LLVM, Clang and lld would all be compiled
    # again (objects_of compiles again on any other option).
    own = {d for d in tool_tablegen if not d.startswith("../")}
    written = {}
    for directory in directories:
        if directory in own:
            continue
        for _, output, _ in tablegen_jobs(directory):
            written.setdefault(output, []).append(directory)
    private = {d for found in written.values() if len(found) > 1 for d in found if not d.startswith("../")}
    includes = ["-I", os.path.join(gen, "include"), "-I", os.path.join(LLVM, "include")]
    for directory in directories:
        if not directory.startswith("../") and directory not in private and directory not in own:
            includes += ["-I", os.path.join(gen, directory)]
    if "clang" in tools:
        includes += ["-I", os.path.join(clang_gen, "include"), "-I", os.path.join(CLANG, "include")]
        # And those of lib/ (lib/AST's Opcodes.inc, lib/Basic's
        # VCSVersion.inc), but not the headers made for programs.
        for directory in clang_directories + ["lib/Basic"]:
            if directory.startswith("lib/") and directory != "lib/Headers":
                includes += ["-I", os.path.join(clang_gen, directory)]
    if "lld" in tools:
        includes += ["-I", os.path.join(lld_gen, "include"), "-I", os.path.join(LLD, "include"),
                     "-I", os.path.join(lld_gen, "Common")]
    common = ["-D__STDC_CONSTANT_MACROS", "-D__STDC_FORMAT_MACROS", "-D__STDC_LIMIT_MACROS", "-DNDEBUG",
              "-ffunction-sections", "-fdata-sections"]
    work = []
    archives = {}

    def compile_command(source, directory):
        path = os.path.join(LLVM, source)
        if source.endswith(".c"):
            return ["clang", *cflags, *common, *BLAKE3_FLAGS, *includes]
        # <cctype> and <ctime> before everything: LLVM's sources use
        # isdigit, tolower, struct tm... without including them, as on
        # Linux they arrive through other headers (libc++'s <cwchar>,
        # which a libc++ without wide characters has not; glibc's).
        # Without <ctime> first, `struct tm` in MCAsmParser.h would
        # even declare a new type, llvm::tm.
        command = ["clang++", *cxxflags, *common, "-include", "cctype", "-include", "ctime", *includes,
                   "-I", os.path.join(LLVM, directory)]
        if directory in private or directory in own:
            command += ["-I", os.path.join(gen, directory)]
        # A target's files include each other from the target's top
        # ("MCTargetDesc/X86BaseInfo.h"), as CMake lets them.
        m = re.match(r"(lib/Target/\w+)", directory)
        if m:
            command += ["-I", os.path.join(LLVM, m.group(1)), "-I", os.path.join(gen, m.group(1))]
        if directory.startswith("utils/TableGen"):
            command += ["-I", os.path.join(LLVM, "utils/TableGen")]
        # Support's own (its target_include_directories): SipHash, from
        # third-party/, and LLVM libc's shared headers, which APFloat's
        # correctly rounded math comes from.
        if directory == "lib/Support":
            command += ["-I", os.path.join(THIRD_PARTY, "siphash", "include"), "-isystem", LIBC]
        if directory.startswith("../") and directory in directories:
            command += ["-I", os.path.join(gen, directory)]
        # LLDB's, its own only (the include path of LLVM's, Clang's and
        # lld's files stays as it was): its headers and generated ones,
        # source/ (its files include "Plugins/..."), and the directory's
        # own generated files (TableGen's .inc, as CMake's
        # CMAKE_CURRENT_BINARY_DIR).
        if directory.startswith("../lldb/"):
            command += ["-I", os.path.join(lldb_gen, "include"), "-I", os.path.join(LLDB, "include"),
                        "-I", os.path.join(lldb_gen, "source"), "-I", os.path.join(LLDB, "source"),
                        "-I", os.path.join(out, os.path.normpath(directory[3:]))]
        # Who made this clang, in front of "clang version 23.1.5", as
        # LLVM's tools say "TheTaaJ LLVM version" (CMake's CLANG_VENDOR,
        # PACKAGE_VENDOR unless set).
        if directory.startswith("../clang"):
            command.append(f'-DCLANG_VENDOR="{values["PACKAGE_VENDOR"]} "')
        # And lld's: "TheTaaJ LLD 23.1.5" (CMake's LLD_VENDOR).
        if directory.startswith("../lld"):
            command.append(f'-DLLD_VENDOR="{values["PACKAGE_VENDOR"]}"')
        return command

    def objects_of(sources, directory):
        objects = []
        for source in sources:
            obj = os.path.normpath(os.path.join(out, "obj", re.sub(r"\.(cpp|c)$", ".o", source)))
            objects.append(obj)
            depfile = obj[:-2] + ".d"
            deps = dependencies(depfile)
            command = compile_command(source, directory) + ["-MD", "-MF", depfile, "-c", os.path.join(LLVM, source),
                                                            "-o", obj]
            # The command it was compiled with, beside it: other options
            # (a new -D) mean compiling again, as a newer source does.
            # An object from before this was kept keeps its build.
            said = obj[:-2] + ".cmd"
            line = " ".join(command) + "\n"
            try:
                with open(said) as f:
                    same = f.read() == line
            except FileNotFoundError:
                same = deps is not None
                if same:
                    write_if_changed(said, line)
            if deps is not None and same and not newer(obj, deps):
                continue
            work.append((source, obj, command, said, line))
        return objects

    for library in needed:
        component = components.by_name[library.lower()]
        sources = list(component.sources)
        if library == "Support":
            sources += [os.path.join(component.directory, f) for f in BLAKE3]
        archives[library] = (os.path.join(out, "lib", "LLVM" + library + ".a"),
                             objects_of(sources, component.directory))

    # The tools' own sources. Clang's, lld's and llvm-ar's mains are not
    # among them, nor llvm-objcopy's and llvm-nm's: CMake writes it
    # (GENERATE_DRIVER), from LLVM's template
    # (llvm/cmake/modules/llvm-driver-template.cpp.in), as here - the
    # function's name is the tool's with "_" for "-" (llvm_ar_main).
    for name, made in (("clang", clang_gen), ("lld", lld_gen), ("llvm-ar", gen), ("llvm-objcopy", gen), ("llvm-nm", gen)):
        if name in tools:
            driver = os.path.join(made, f"tools/{os.path.basename(TOOL_DIRECTORIES[name])}/{name}-driver.cpp")
            write_if_changed(driver, DRIVER_MAIN.replace("@TOOL_NAME@", name.replace("-", "_")))
            wanted[name][0].append(driver)
    tool_objects = {name: objects_of(wanted[name][0], TOOL_DIRECTORIES[name]) for name in tools}

    failures = []
    if work:
        print(f"  CXX     {len(work)} files of LLVM ({arch}), {JOBS} at a time")
        with concurrent.futures.ThreadPoolExecutor(JOBS) as pool:
            def compile_one(job):
                source, obj, command, said, line = job
                os.makedirs(os.path.dirname(obj), exist_ok=True)
                if os.path.exists(said):
                    os.remove(said)  # until it compiles with this command
                code, text = run(command)
                if not code:
                    write_if_changed(said, line)
                return source, (code, text)
            for source, (code, text) in pool.map(compile_one, work):
                if code:
                    failures.append(source)
                    print(f"build-llvm: {source} did not compile:\n{text}", file=sys.stderr)
                    if not keep_going:
                        pool.shutdown(cancel_futures=True)
                        break
    if failures:
        fail(f"{len(failures)} files did not compile")

    for library, (archive, objects) in archives.items():
        if newer(archive, objects):
            os.makedirs(os.path.dirname(archive), exist_ok=True)
            if os.path.exists(archive):
                os.remove(archive)
            code, text = run([AR, "rcs", archive, *objects])
            if code:
                fail(f"cannot archive {library}:\n{text}")
        # As `-lLLVM<name>` finds it (llvm-config's way of naming them,
        # which rustc's build reads).
        if only_libraries:
            named = os.path.join(os.path.dirname(archive), "lib" + os.path.basename(archive))
            if not os.path.islink(named):
                os.symlink(os.path.basename(archive), named)
    # And under the name each was asked for, where that is CMake's and not
    # this script's (llvm-config's LLVMipo, LLVMScalarOpts, LLVMObjCARCOpts
    # are LLVMIPO, LLVMScalar, LLVMObjCARC here).
    for name in only_libraries:
        archive = archives[components.by_name[name.lower()].name][0]
        named = os.path.join(os.path.dirname(archive), "libLLVM" + name + ".a")
        if not os.path.exists(named):
            os.symlink(os.path.basename(archive), named)

    # 3b. The headers clang brings with it (stddef.h, stdarg.h, the
    # intrinsics: lib/Headers, and those made from .td files), in
    # OUT/lib/clang/23/include, where a clang in OUT/bin looks for them.
    if "clang" in tools:
        resource = os.path.join(out, "lib", "clang", read_values("clang-config.txt")["CLANG_VERSION_MAJOR"], "include")
        os.makedirs(resource, exist_ok=True)
        made = [os.path.join(clang_gen, "lib/Headers", o) for _, o, _ in clang_tablegen_jobs("../clang/lib/Headers")]
        for path in [os.path.join(CLANG, "lib/Headers", n) for n in sorted(os.listdir(os.path.join(CLANG, "lib/Headers")))
                     if n.endswith(".h") or n == "module.modulemap"] + made:
            copy = os.path.join(resource, os.path.basename(path))
            if newer(copy, [path]):
                with open(path, "rb") as f, open(copy, "wb") as g:
                    g.write(f.read())

    # 4. The tools. TAAJ_LLVM_LINK says how: the linker and its flags,
    # with {objects} and {output} in their places.
    link = os.environ.get("TAAJ_LLVM_LINK")
    if not link and tools:
        fail("TAAJ_LLVM_LINK is not set")
    for tool in tools:
        output = os.path.join(out, "bin", tool)
        objects = list(tool_objects[tool])
        for l in wanted[tool][1]:
            if l in OBJECT_LIBRARIES:
                objects += archives[l][1]
        libraries = [archives[l][0] for l in wanted[tool][1] if l not in OBJECT_LIBRARIES]
        # The files the link command names (libc.a, libc++.a, the
        # linker script) count too: a new C library means a new tool.
        named = [w for w in link.split() if os.path.isfile(w)]
        if not newer(output, objects + libraries + named + [os.path.join(ROOT, "user", "cxx.ld")]):
            continue
        os.makedirs(os.path.dirname(output), exist_ok=True)
        print(f"  LD      {tool} ({arch})")
        command = []
        for word in link.split():
            if word == "{objects}":
                command += objects + ["--start-group"] + libraries + ["--end-group"]
            elif word == "{output}":
                command.append(output)
            else:
                command.append(word)
        code, text = run(command)
        if code:
            fail(f"cannot link {tool}:\n{text}")
        set_stack(output, STACK)


if __name__ == "__main__":
    main()
