#!/usr/bin/env python3
"""set-stack.py - the stack a TheTaaJ program asks for, written into its
PT_GNU_STACK header (k230-llvmpipe-1).

    usage: set-stack.py PROGRAM BYTES

The kernel gives a program that does not ask 64 KiB; one that runs
LLVM's code generator (llvmpipe's shaders compiled as it draws, LLVM's
tools) needs what Clang asks of Linux, 8 MiB. tools/build-llvm.py
writes it so for LLVM's tools; this is the same function for programs
built elsewhere (tools/build-mesa.sh's glspin and osmesa-test, the
Makefile's llvmjit).
"""

import importlib.util
import os
import sys

# build-llvm.py is read as a module, not cached: no tools/__pycache__.
sys.dont_write_bytecode = True
if len(sys.argv) != 3:
    sys.exit("usage: set-stack.py PROGRAM BYTES")
spec = importlib.util.spec_from_file_location(
    "build_llvm", os.path.join(os.path.dirname(os.path.abspath(__file__)), "build-llvm.py"))
build_llvm = importlib.util.module_from_spec(spec)
spec.loader.exec_module(build_llvm)
build_llvm.set_stack(sys.argv[1], int(sys.argv[2], 0))
