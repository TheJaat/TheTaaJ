# Define subdirectories
BOOTLOADER_DIR = bootloader
KERNEL_DIR = kernel

# The system's own tools - mkfs.fat, fsck.exfat, mkntfs, e2fsck, sfdisk -
# are in /usr/sbin and /sbin, which a user's PATH may not have: after
# whatever it has, so that nothing it finds first changes.
export PATH := $(PATH):/usr/sbin:/sbin

.PHONY: all clean run iso ramdisk modules servers librt disk tfstool tfsdisk tfstool-rs tfscheck fatcheck ext4check ntfscheck exfatmake \
        kernel64 iso64 run64 run-disk boot64-test smp64-test big64-test kernel64-test coverage coverage-raise fault64-test test64 test64-again \
        uefi-loader run64-uefi boot64-uefi-test uefi-menu64-test bios-menu64-test uefi-place64-test aarch64-esp run-aarch64-uefi aarch64-uefi-test aarch64-menu-test user64 libc64 cprogs64 cput libc-test \
        tcc64 tcc-aarch64 tcc64-test aarch64-tcc-test nasm64 nasm-aarch64 nasm-host nasm64-test aarch64-nasm-test cxx64 cxx-aarch64 cxx64-test aarch64-cxx-test \
        pdpmake64 pdpmake-aarch64 make64-test aarch64-make-test libmake64-test aarch64-libmake-test pipe64-test aarch64-pipe-test imaged64-test aarch64-imaged-test thread64-test wake64-test aarch64-thread-test bigmem64-test aarch64-bigmem-test basics64-test aarch64-basics-test ground64-test aarch64-ground-test vector64-test tlbstress64-test ground2-64-test aarch64-ground2-test handles64-test aarch64-handles-test times64-test aarch64-times-test pages64-test aarch64-pages-test zlib64 zlib-aarch64 jobs64-test aarch64-jobs-test jobcheck64-test aarch64-jobcheck-test eintr64-test aarch64-eintr-test shm64-test aarch64-shm-test libcports64-test aarch64-libcports-test pass64-test aarch64-pass-test \
        llvm64 llvm-aarch64 host-llvm clang-tblgen lldb64 lldb-aarch64 host-lldb-tblgen lldb64-native-test aarch64-lldb-native-test llvm64-test clang64-test aarch64-clang-test aarch64-llvm-test llvm-put llvm-put-aarch64 secureboot64-test crashrec64-test crashwords64-test crashstop64-test netdebug64-test netdebug-cards64-test aarch64-netdebug-test aarch64-crashrec-test kernel-key aarch64-secureboot-test aarch64-noncoherent-test aarch64-its-test aarch64-schedbench-test aarch64-sdhci-test aarch64-crypt-root-test aarch64-discard-test aarch64-kill-test aarch64-usbaudio-test aarch64-inithang-test aarch64-smp-test la57-64-test kernel-riscv64 riscv64-test user-riscv64 cprogs-riscv64 cprogs-riscv64-locked riscv64-disk riscv64-disk-test riscv64-pci-test riscv64-noncoherent-test riscv64-net-test riscv64-netdebug-test run-riscv64 run-riscv64-screen kernel-loongarch64 loongarch64-test user-loongarch64 cprogs-loongarch64 cprogs-loongarch64-locked user-ppc64le user-s390x user-mips64el user-sparc64 percpu-test libc-percpu-check host-llvm-all kernel-mips64el mips64el-test kernel-sparc64 sparc64-test kernel-s390x s390x-test s390x-disk cprogs-s390x cprogs-mips64el cprogs-sparc64 mips64el-disk sparc64-disk kernel-ppc64le ppc64le-disk ppc64le-test cprogs-ppc64le numa64-test cpuoff64-test aarch64-numa-test

# Default target
all: $(BUILD_DIR) build-bootloader build-kernel iso disk tfsdisk

# Build directory
BUILD_DIR = build
# The kana method's words, made from IPAdic (k234-k232-rest-1; the rule
# is by languages64-test).
IPADIC_WORDS = $(BUILD_DIR)/ipadic.imewords
# crypto's audited C, for each kind of code (the rule, below user64):
# here, before any target names it as a prerequisite.
CRYPTO_C_DIR    = $(BUILD_DIR)/crypto-c
CRYPTO_C_INPUTS := tools/crypto-c.sh $(shell find ports/monocypher ports/bearssl ports/mlkem-native ports/mldsa-native ports/hacl-blake2s crypto/c libc/include -type f 2>/dev/null)

# ISO-related variables
ISO_DIR = iso
ISO_IMG = $(BUILD_DIR)/image.iso

# Bootloader build variables
BOOTLOADER_BUILD_DIR = bootloader/$(BUILD_DIR)
STAGE1_BUILD_DIR = $(BOOTLOADER_BUILD_DIR)/stage1
STAGE2_BUILD_DIR = $(BOOTLOADER_BUILD_DIR)/stage2
STAGE1_BIN = $(STAGE1_BUILD_DIR)/stage1.bin
# The master boot record of an image written to a USB stick.
MBR_BIN    = $(STAGE1_BUILD_DIR)/mbr.bin
# An installed disk's stage1, for a BIOS (K134's BIOS half): loads
# stage2 from the gap after the GPT.
DISKBOOT_BIN = $(STAGE1_BUILD_DIR)/diskboot.bin
STAGE2_BIN = $(STAGE2_BUILD_DIR)/stage2.bin

KERNEL_BUILD = kernel/$(BUILD_DIR)
KERNEL_ELF = $(KERNEL_BUILD)/kernel.elf

# Ensure the build directory exists
$(BUILD_DIR):
	@echo "Creating build directory..."
	mkdir -p $(BUILD_DIR)

# Build the bootloader
# revision.h's count (m4-all-1): with SOURCE_DATE_EPOCH (always set, the
# commit's time) the revision tool keeps the count it finds in the
# working tree's revision.h. A tree that built the loaders before repro-1
# counted it up there (429 where the commit says 427), so its stage2.bin
# differed from a fresh checkout's and from TheTaaJ's own build of the
# same commit (self-build-plan-test: revision.h, stage2.bin and the ISO
# apart). The committed count is put back first - the count line alone,
# so an unchanged file stays unchanged for make. Not in a tree without
# git (TheTaaJ's self-build), whose revision.h is the commit's.
build-bootloader: $(BUILD_DIR)
	@echo "Building bootloader..."
	@want=$$(git -C $(BOOTLOADER_DIR) show HEAD:headers/revision.h 2>/dev/null | sed -n 's/^#define REVISION_BUILD //p'); \
	file=$(BOOTLOADER_DIR)/headers/revision.h; \
	if [ -n "$$want" ] && [ -n "$(SOURCE_DATE_EPOCH)" ] && [ -f $$file ] && ! grep -qx "#define REVISION_BUILD $$want" $$file; then \
	    sed -i "s/^#define REVISION_BUILD .*/#define REVISION_BUILD $$want/" $$file; \
	    echo "build-bootloader: revision.h's count put back to the committed $$want (counted up by a build from before repro-1)"; \
	fi
	$(MAKE) -C $(BOOTLOADER_DIR)

# Build the kernel
build-kernel: $(BUILD_DIR)
	@echo "Building kernel..."
	$(MAKE) -C $(KERNEL_DIR)

# Ramdisk.
#
# The packing tool is built by kernel/tools/ramdisk as part of the kernel
# build, so the path below points at where that puts it. The tool is a
# HOST binary (plain gcc), not a cross-compiled one - it runs here, on
# the build machine.
RD_TOOL = $(KERNEL_DIR)/build/tools/ramdisk/ramdisk
RAMDISK_IMG = $(BUILD_DIR)/RAMDISK.MDR
MODULE_DIR = $(BUILD_DIR)/modules
MODULE_BINS = $(MODULE_DIR)/hello.mod $(MODULE_DIR)/user.mod \
              $(MODULE_DIR)/echo.mod $(MODULE_DIR)/talker.mod \
              $(MODULE_DIR)/mathsrv.mod $(MODULE_DIR)/mathcli.mod \
              $(MODULE_DIR)/ps2.mod \
              $(MODULE_DIR)/pci.mod $(MODULE_DIR)/serial.mod \
              $(MODULE_DIR)/init.mod $(MODULE_DIR)/regsrv.mod \
              $(MODULE_DIR)/calcsrv.mod $(MODULE_DIR)/calccli.mod \
              $(MODULE_DIR)/ata.mod $(MODULE_DIR)/fat32.mod $(MODULE_DIR)/fsls.mod $(MODULE_DIR)/sh.mod $(MODULE_DIR)/tfs.mod
RAMDISK_SRC = $(wildcard ramdisk-src/*)

# Loadable modules. Cross-compiled, but only to .o - they are relocated
# by the kernel at load time, never linked.
# The user-space runtime must exist before any server links against it.
librt:
	@echo "Building librt..."
	$(MAKE) -C librt ROOT_DIR=$(abspath .)

servers: librt
	@echo "Building servers..."
	$(MAKE) -C servers ROOT_DIR=$(abspath .)

modules: servers
	@echo "Building modules..."
	$(MAKE) -C modules ROOT_DIR=$(abspath .)

# Depends on build-kernel rather than on $(RD_TOOL) directly: the tool
# does not exist until the kernel build has run, and there is no rule
# here that knows how to make it.
tfstool:
	@echo "Building the TaajFS host tool..."
	$(MAKE) -C tools/tfs ROOT_DIR=$(abspath .)

ramdisk: build-kernel modules tfstool
	@echo "Packing ramdisk..."
	mkdir -p $(BUILD_DIR)
	$(RD_TOOL) $(RAMDISK_IMG) $(RAMDISK_SRC) $(MODULE_BINS)

# Create the ISO image
iso: $(STAGE1_BIN) $(STAGE2_BIN) ramdisk mkiso
	@echo "Creating ISO image..."
	mkdir -p $(ISO_DIR)/boot
	mkdir -p $(ISO_DIR)/kernel
	mkdir -p $(ISO_DIR)/saample
	cp $(STAGE1_BIN) $(ISO_DIR)/
	cp $(STAGE2_BIN) $(ISO_DIR)/
	cp $(KERNEL_ELF) $(ISO_DIR)/kernel/
	cp $(RAMDISK_IMG) $(ISO_DIR)/
	$(MKISO) -b stage1.bin -o $(ISO_IMG) $(ISO_DIR)

# A FAT32 disk image, built with the host tools. Using mkfs.vfat rather
# than writing our own formatter is deliberate: when a read comes back
# wrong, an independent implementation settles whether the disk or the
# driver is at fault.
DISK_IMG = $(BUILD_DIR)/disk.img

disk:
	@command -v mkfs.vfat >/dev/null || { \
	    echo "mkfs.vfat not found - install dosfstools and mtools"; exit 1; }
	@command -v mcopy >/dev/null || { \
	    echo "mcopy not found - install mtools"; exit 1; }
	@echo "Building FAT32 disk image..."
	mkdir -p $(BUILD_DIR)
	dd if=/dev/zero of=$(DISK_IMG) bs=1M count=64 2>/dev/null
	mkfs.vfat -F 32 -n TAAJDISK $(DISK_IMG) >/dev/null
	echo "hello from a real FAT32 volume" > $(BUILD_DIR)/hello.txt
	mcopy -i $(DISK_IMG) $(BUILD_DIR)/hello.txt ::HELLO.TXT
	mcopy -i $(DISK_IMG) README.md ::README.MD
	@echo "  FAT32 disk image ready"

# The Rust rewrite of tfstool. Not part of `all` yet: it needs cargo,
# and the C tool remains the one the build uses.
.PHONY: mkiso esptool rustc-remap check-i686 kernel-i686 run-i686 user-i686 ctls-i686 cprogs-i686 i686-disk i686-test user-armv7 cprogs-armv7 kernel-armv7 run-armv7 armv7-test user-riscv32 kernel-riscv32 run-riscv32 riscv32-test cprogs-riscv32 cprogs-riscv32-locked
mkiso:
	cd tools/mkiso && cargo build --release -q

# TheTaaJ's own EFI partitions (selfbuild-6): mkfs.fat, mmd and mcopy's
# image, byte for byte, made with TheTaaJ's FAT code - for the host's
# check (image-build-host-test); TheTaaJ's is built by disktools64.
ESPTOOL = tools/esptool/target/release/esptool
esptool:
	cd tools/esptool && cargo build --release -q

# The rustc wrapper of TheTaaJ's build of itself (selfbuild-7), for the
# host's run of it (self-build-plan-test); TheTaaJ's by disktools64.
RUSTC_REMAP = tools/rustc-remap/target/release/rustc-remap
rustc-remap:
	cd tools/rustc-remap && cargo build --release -q

tfstool-rs: $(CRYPTO_C_DIR)/host/libtaaj_audited.a
	@echo "Building the Rust tfstool..."
	cd tools/tfstool-rs && cargo build --release
	@# pkgtool (J98, J100): every test disk is made of packages, signed
	@# with this tree's own key - made once, never committed.
	cd tools/pkgtool && cargo build --release
	@mkdir -p $(BUILD_DIR) && { [ -f $(SIGNING_KEY).seed ] || $(PKGTOOL) key $(SIGNING_KEY) > /dev/null; }

# Unit tests for the Rust tool, then a cross-check of the two tools
# against each other, and of its GPT against gdisk's and util-linux's.
tfscheck: tfstool tfstool-rs
	cd tools/tfstool-rs && cargo test
	sh tools/tfstool-rs/crosscheck.sh
	@# K11: the GPT tfstool writes and reads, against sgdisk's and sfdisk's.
	sh tools/tfstool-rs/gpt-check.sh

# J68: the fat crate's own tests, then the crate on real FAT volumes,
# held to mtools and fsck.fat (tools/fat-check.sh). J119: the exFAT
# volumes the tests make, kept in EXFAT_SAMPLES, and mkfs.exfat's, held
# to exfatprogs (tools/exfat-check.sh).
EXFAT_SAMPLES = $(BUILD_DIR)/exfat-samples
fatcheck:
	rm -rf $(EXFAT_SAMPLES) && mkdir -p $(EXFAT_SAMPLES)
	cd fat && EXFAT_SAMPLES=$(abspath $(EXFAT_SAMPLES)) cargo test
	cd fat && cargo build --release --example fattool
	sh tools/fat-check.sh fat/target/release/examples/fattool
	sh tools/exfat-check.sh fat/target/release/examples/fattool $(EXFAT_SAMPLES)

# The ext4 crate (J119): its tests, which make volumes with mkfs.ext4,
# then tools/ext4-check.sh - volumes of seven kinds read back by ext4tool
# as the tree they were made from. Both need e2fsprogs, and say so
# without it.
ext4check:
	cd ext4 && cargo test
	cd ext4 && cargo build --release --example ext4tool
	sh tools/ext4-check.sh ext4/target/release/examples/ext4tool

# The ntfs crate (J119): its tests, which make volumes with mkntfs and
# fill them through ntfs-3g (FUSE), then tools/ntfs-check.sh - a tree
# copied onto volumes of three cluster sizes, read back by ntfstool. Both
# need ntfs-3g and FUSE, and say so without them.
ntfscheck:
	cd ntfs && cargo test
	cd ntfs && cargo build --release --example ntfstool
	sh tools/ntfs-check.sh ntfs/target/release/examples/ntfstool

TFS_IMG = $(BUILD_DIR)/tfs.img

# The second drive, formatted with our own filesystem and populated by
# the host tool - which is also how we check afterwards what the OS
# wrote to it.
tfsdisk: tfstool
	@echo "Building TaajFS disk image..."
	$(BUILD_DIR)/tools/tfstool mkfs $(TFS_IMG) 4096
	echo "a file on TaajFS, written from the host" > $(BUILD_DIR)/tfs-hello.txt
	$(BUILD_DIR)/tools/tfstool put $(TFS_IMG) hello.txt $(BUILD_DIR)/tfs-hello.txt
	@echo "  TaajFS disk image ready"

# Run the bootloader in QEMU
run: iso
	@echo "Running the bootloader in QEMU..."
	qemu-system-x86_64 -m 512M -cdrom $(ISO_IMG) -boot d \
		-drive file=$(DISK_IMG),format=raw,if=ide,index=0,media=disk \
		-drive file=$(TFS_IMG),format=raw,if=ide,index=1,media=disk \
		-serial stdio

# ---- the 64-bit kernel (Era 1) ---------------------------------------
#
# The same stage1/stage2 boot it: stage2 reads the ELF class and takes the
# long-mode path for an ELF64 kernel. The 32-bit system above is unchanged
# and stays the reference.

# The Rust kernel and its interface (abi) live in the kernel repository,
# beside the 32-bit C kernel.
KERNEL64_DIR = kernel/kernel64

# rustup installs cargo and rustc in ~/.cargo/bin, and adds it to PATH
# only in shells started after the install. Prepend it here so the build
# works from any shell; `export` passes it on to scripts and sub-makes.
export PATH := $(HOME)/.cargo/bin:$(PATH)
# The host's own LLVM, the release TheTaaJ's port is (journal entry
# 104): clang, ld.lld, llvm-ar, the tblgens, llc and llvm-mc, from
# tools/build-host-llvm.sh. First on PATH, so everything C and C++ is
# built by it; libc++ 23's headers need a clang of 21 or later, and the
# byte-for-byte checks the same release on both sides.
HOST_LLVM_VERSION = 23.1.5
# Which build of it (K166): llvm-23.1.5, X86 and AArch64 only, the one
# every tree has; or llvm-23.1.5-all, every Tier 1-3 CPU of
# docs/port-contract.md (X86, AArch64, ARM, RISCV, LoongArch, PowerPC,
# SystemZ, Mips, Sparc), built beside it by `make host-llvm-all` and
# switched to by HOST_LLVM_NAME=llvm-23.1.5-all - not yet the default:
# the RISC-V and LoongArch builds still take the system's clang
# (SYSTEM_PATH, below) and would move to 23 with it, which wants a full
# test first. The port (llvm64, llvm-aarch64) is configured with the
# same list (LLVM_PORT_TARGETS).
HOST_LLVM_NAME = llvm-$(HOST_LLVM_VERSION)
HOST_LLVM := $(CURDIR)/host-tools/$(HOST_LLVM_NAME)
LLVM_ALL_TARGETS = X86;AArch64;ARM;RISCV;LoongArch;PowerPC;SystemZ;Mips;Sparc
LLVM_PORT_TARGETS = $(if $(filter %-all,$(HOST_LLVM_NAME)),$(LLVM_ALL_TARGETS),X86;AArch64)
# The kernel on an image keeps its symbols and loses its debug lines
# (image-strip-1): by LLVM 23.1.5's llvm-objcopy, the release TheTaaJ
# runs itself (llvm64), not the host's GNU strip - a self-build on
# TheTaaJ (J97/J25) has only LLVM's, and GNU strip writes the same
# sections in another order (.rela.dyn and .dynsym, .shstrtab's place):
# the same size, a different file, so a different signature and ISO.
# The loaders read program headers only; the order of sections is
# nothing to them.
# Its flags by themselves: the self-build's PC driver runs the same
# (selfbuild-7; make self-build-scripts writes them into it).
KERNEL_STRIP_FLAGS = --strip-debug
KERNEL_STRIP = $(HOST_LLVM)/bin/llvm-objcopy $(KERNEL_STRIP_FLAGS)
# The PATH before LLVM 23 is put first: the host's own tests (tools-check,
# libc-test) build programs for the host with ASan and UBSan, checked
# against glibc and GNU's tools, and are built by the system's clang -
# the host LLVM 23 has no sanitizer runtimes (compiler-rt), and they need
# nothing of 23's.
# Without LLVM 23's directory, however often it is in PATH already: a
# make started by a make (test64's steps are) has it first from the one
# above, and a SYSTEM_PATH of $(PATH) alone still found 23's clang
# (llvm-23b's second night run).
SYSTEM_PATH := $(subst $(HOST_LLVM)/bin:,,$(PATH))
# First on PATH whether it is built yet or not: a directory that is not
# there is passed over, and a make that builds it (host-llvm, from a
# fresh checkout) finds it there for what comes after. Put first only
# once it existed, it was missing for the rest of the make that built it
# (rustc-aarch64-1's fresh build).
export PATH := $(HOST_LLVM)/bin:$(SYSTEM_PATH)
# Said before a C++ build without it: libc++ 23 with an older clang fails
# in its first header ("attribute '__visibility__' is not supported").
# Asked when the recipe runs, not when make starts: in a fresh checkout,
# host-llvm builds it earlier in the same make.
need-host-llvm = @[ -x "$(HOST_LLVM)/bin/clang" ] || { echo "LLVM 23 for the host is not built: make host-llvm first (an hour or two; make test64 does it)"; exit 1; }
KERNEL64_ELF = $(KERNEL64_DIR)/target/x86_64-unknown-none/release/kernel64
ISO64_DIR    = $(BUILD_DIR)/iso64
# The kernel's signature (K107) is kept beside the ISO's tree, not in it:
# only the UEFI loader reads it, from the ESP (efiboot.img) and from
# /boot on a disk, and mkiso refuses "kernel.elf.sig" - ISO 9660 names have
# one dot (boot-4's night test, 2026-12-06: `make iso64` stopped there).
KERNEL64_SIG = $(BUILD_DIR)/kernel64.elf.sig
BIG64_SIG    = $(BUILD_DIR)/big64-kernel.elf.sig
ISO64_IMG    = $(BUILD_DIR)/image64.iso
SERIAL64_LOG = $(BUILD_DIR)/serial64.log
UEFI64_LOG   = $(BUILD_DIR)/serial64-uefi.log

# What the boot tests type at the idle kernel - with a typo corrected by
# Backspace - and the line it must echo back.
# F12 crashes the keyboard driver on purpose; "/" waits for init to
# restart it; then the line is typed to the new driver.
# Near the end, programs that never end are stopped with Ctrl+C; and a
# line typed and abandoned with Ctrl+C ("oops") must not run - if it
# did, the last line would not be "ps", and the check that ps ran twice
# would fail. The "~" before it waits for the shell to be back at its
# prompt: keys typed while a program runs belong to that run (a Ctrl+C
# among them stops the program), and this one is meant for the prompt.
# C programs: compiled by Clang for a bare x86_64 machine, linked with
# libc.a (libc/, the taaj runtime under C names) by the same linker
# script as the Rust programs, and put on the disk as files. Without
# Clang and lld there are none, and the tests do not ask for them.
HAVE_CC     := $(shell command -v clang >/dev/null && command -v ld.lld >/dev/null && echo yes)
# The host's lldb, for lldb64-test and aarch64-lldb-test: LLDB if given,
# else lldb on the PATH. Without one, both say so and pass, building
# nothing.
HAVE_LLDB   := $(shell command -v "$(or $(LLDB),lldb)" >/dev/null && echo yes)
LIBC_DIR     = libc
# The library is made in two halves: the Rust half by cargo, and the
# half written in C (libc/c: printf) by Clang, added to a copy of it.
# Both halves hard float (hardfloat-1): the Rust half's target is
# targets/x86_64-unknown-none-hardfloat.json (user/.cargo/config.toml
# says why), built from source with the pinned rustc, which needs
# RUSTC_BOOTSTRAP=1 (USER_CARGO).
USER_TARGET  = x86_64-unknown-none-hardfloat
USER_CARGO   = RUSTC_BOOTSTRAP=1 cargo
LIBC_RUST_A  = $(LIBC_DIR)/target/$(USER_TARGET)/release/libc.a
C_BIN        = $(BUILD_DIR)/c
# cwords is standard C and nothing else, so the same file is also
# compiled for this machine, with this machine's compiler and library.
# The boot tests run both on the same input and compare what they print.
HOST_CC      = cc
CWORDS_HOST  = $(C_BIN)/host-cwords
# The same for cprimes. Four copies of it are run at once in the boot
# tests, typed one after another, then four of cfloat, then `time wait`.
# Each copy must still be running when `time wait` is typed, or the
# shell's wait sees only their last moments and "four programs at once"
# cannot be shown. Emulated (TCG), 24000000 is long enough. Under KVM a
# copy runs about as fast as on the host and ends while the rest is still
# being typed, so the x86_64 boot tests ask for more there (measured on
# MaK, an i7-13620H). AArch64 is emulated everywhere and keeps the first.
CPRIMES_HOST = $(C_BIN)/host-cprimes
# The accelerator every x86_64 QEMU uses, the test scripts' (qemu-boot.sh
# reads it) and make run64's: KVM when /dev/kvm can be opened, else QEMU
# emulates. Worked out once; `make test64 TAAJ_ACCEL=tcg` emulates anyway.
ifndef TAAJ_ACCEL
TAAJ_ACCEL := $(shell [ -r /dev/kvm ] && [ -w /dev/kvm ] && echo kvm || echo tcg)
endif
export TAAJ_ACCEL
CPRIMES_LIMIT_TCG = 24000000
CPRIMES_LIMIT_KVM = 48000000
CPRIMES_LIMIT = $(CPRIMES_LIMIT_TCG)
CPRIMES_LIMIT_X86 = $(if $(filter kvm,$(TAAJ_ACCEL)),$(CPRIMES_LIMIT_KVM),$(CPRIMES_LIMIT_TCG))
# A number as keys to type: 24000000 -> 2 4 0 0 0 0 0 0.
spell-keys = $(shell echo $(1) | sed 's/./& /g')
LIBC_A       = $(C_BIN)/libc.a
LIBC_C       = format stdio fcntl ctype stdlib inet float setjmp time abort fp128 math scan locale atexit signal mmap users unix fenv dlfcn \
               temp wide threads syslog ioctl termios complex_ops intl \
               posix locale_l catalog monetary utmpx aio getdate \
               $(addprefix libm/,$(LIBM)) $(addprefix musl/,$(LIBC_MUSL))
# libc/c/musl: musl's string, random-number, strptime and search.h
# functions (J86), and crypt (libc-conf-1); its UPSTREAM says which and
# why.
LIBC_MUSL    = memmem strtok strtok_r strverscmp random drand48 lrand48 mrand48 __rand48_step __seed48 seed48 srand48 \
               lcong48 strptime hsearch insque lsearch tsearch tdelete tdestroy tfind twalk \
               btowc c16rtomb c32rtomb internal mblen mbrlen mbrtoc16 mbrtoc32 mbrtowc mbsinit mbsnrtowcs mbsrtowcs \
               mbstowcs mbtowc wcrtomb wcsnrtombs wcsrtombs wcstombs wctob wctomb \
               iswalnum iswalpha iswblank iswcntrl iswctype iswdigit iswgraph iswlower iswprint iswpunct iswspace \
               iswupper iswxdigit towctrans wcswidth wctrans wcwidth \
               wcscasecmp wcscasecmp_l wcscat wcschr wcscmp wcscpy wcscspn wcsdup wcslen wcsncasecmp wcsncasecmp_l \
               wcsncat wcsncmp wcsncpy wcsnlen wcspbrk wcsrchr wcsspn wcsstr wcstok wcswcs wmemchr wmemcmp wmemcpy \
               wmemmove wmemset \
               regcomp regexec regerror tre-mem iconv iconv_close nftw ftw utf8_mbrtowc utf8_wcrtomb \
               crypt crypt_r crypt_blowfish crypt_des crypt_md5 crypt_sha256 crypt_sha512 encrypt
LIBC_C_X86   = $(LIBC_C) $(addprefix libm/,$(LIBM_LD_X86))
# The options each file of libc/c is compiled with, after TAAJ_CFLAGS
# (or the other CPUs'): LIBC_PART_FLAGS for all (the reasons are below,
# at LIBM), LIBC_MUSL_FLAGS for musl's (libc/c/musl, as upstream writes
# them), LIBC_LD128_FLAGS for AArch64's and RISC-V's 128-bit long
# double (libc/c/libm/ld128). Named here, not only in the recipes, for
# tools/selfbuild-libc.py, which writes the same compiles out for
# TheTaaJ's own clang (selfbuild-2).
LIBC_PART_FLAGS  = -ffp-contract=off -ffp-exception-behavior=strict -Wno-shift-op-parentheses
LIBC_MUSL_FLAGS  = -Wno-sign-compare -Wno-unused-parameter -Wno-missing-braces -Wno-bitwise-op-parentheses -Wno-logical-op-parentheses -Wno-string-plus-int
LIBC_LD128_FLAGS = -Wno-missing-braces -Wno-unused-variable
LIBC_C_A64   = $(LIBC_C) $(addprefix libm/,$(LIBM_LD_A64))
# libc/c/libm: musl's sin, exp, log, pow and the rest (journal entry 074),
# and floats.c, TheTaaJ's float versions of them. Each its own file, as
# in musl: they share names for their constants. Compiled with
# -ffp-contract=off (a*b+c stays two roundings, as musl's error bounds
# assume) and -Wno-shift-op-parentheses (musl writes x>>64-d, and the
# files stay as musl has them).
LIBM         = __math_oflow __math_uflow __math_xflow __math_invalid __math_divzero __rem_pio2_large __rem_pio2 \
               __sin __cos __tan sin cos tan asin acos atan atan2 __expo2 expm1 exp_data exp exp2 sinh cosh tanh \
               log_data log log2_data log2 log10 log1p pow_data pow cbrt asinh acosh atanh fma floats \
               erf lgamma lgamma_r tgamma remquo sincos exp10 scalb j0 j1 jn signgam nexttoward nexttowardf fmaf \
               $(LIBM_COMPLEX)
# complex.h (J86), musl's src/complex: every function, for both CPUs.
LIBM_COMPLEX = \
               __cexp __cexpf cabs cabsf cabsl cacos cacosf cacosh cacoshf cacoshl cacosl carg cargf cargl \
               casin casinf casinh casinhf casinhl casinl catan catanf catanh catanhf catanhl catanl ccos \
               ccosf ccosh ccoshf ccoshl ccosl cexp cexpf cexpl cimag cimagf cimagl clog clogf clogl conj \
               conjf conjl cpow cpowf cpowl cproj cprojf cprojl creal crealf creall csin csinf csinh csinhf \
               csinhl csinl csqrt csqrtf csqrtl ctan ctanf ctanh ctanhf ctanhl ctanl
# The long double functions (J34), musl's, on both CPUs: the x87's 80-bit
# long double on the PC, IEEE's 128-bit one on AArch64 - musl computes
# some of those in double (its FIXMEs). Until J86 AArch64 had only a few:
# the Rust half's support library was thought to give the rest, and does
# not (LIBC_RUST_PRIVATE hides what it has of them), so a C program
# calling logl there did not link. libc-test did not see it: its long
# double tables are the x87's, and its AArch64 tests call nothing.
LIBM_LD_X86  = __rem_pio2l __sinl __cosl __tanl __polevll __invtrigl __math_invalidl sqrt_data sqrtl truncl tgammal \
               tanl tanhl sinl sinhl sincosl scalblnl roundl rintl remquol remainderl powl exp10l nexttowardl nextafterl \
               nearbyintl modfl lroundl lrintl logl logbl log2l log1pl log10l llroundl llrintl lgammal ilogbl hypotl \
               frexpl fmodl fminl fmaxl fmal floorl fdiml expm1l expl exp2l erfl cosl coshl ceill cbrtl atanl atanhl \
               atan2l asinl asinhl acosl acoshl
# AArch64's 128-bit long double (J106): musl computes 16 of its functions
# in double ("TODO: broken implementation"); there they are FreeBSD's
# msun ld128 code instead, in 113 bits, and tgammal Arm's tgamma128
# (libc/c/libm/ld128, its COPYRIGHT and LICENSE files; checked on the host
# against libquadmath by make ld128-test).
LIBM_LD_MUSL_DOUBLE = logl log2l log10l log1pl expl expm1l powl erfl lgammal tgammal \
               sinhl coshl tanhl asinhl acoshl atanhl
LIBM_LD128   = ld128/s_logl ld128/s_expl ld128/e_powl ld128/s_erfl ld128/e_lgammal_r ld128/e_lgammal \
               ld128/e_coshl ld128/e_sinhl ld128/s_tanhl ld128/s_asinhl ld128/e_acoshl ld128/e_atanhl ld128/b_tgammal
LIBM_LD_A64  = $(filter-out $(LIBM_LD_MUSL_DOUBLE),$(LIBM_LD_X86)) $(LIBM_LD128)
# The Rust half is built for targets without floating-point registers,
# and its support library's floating-point helpers (__multf3 and the
# like, for AArch64's 128-bit long double) and the few maths functions
# it has (sqrtf, ...) take and return their numbers the way such a
# target does: in general registers. C here passes them in FP and vector
# registers. So in libc.a those are made local - invisible to the linker
# - before the C half joins it: a C program then links with the C
# library's own (libc/c/fp128.c, float.c), or not at all, never with
# one that would read its arguments from the wrong registers.
# Since hardfloat-1 the Rust half has floating-point registers, and its
# support library has every maths function, as one object (build-std):
# a program that needed anything of that object got its weak log1p,
# expm1, sinh, tgamma and the rest too, before the linker came to ours.
# Rust's do not raise C's exception flags as they must (libc-test's
# math/log1p and seven more, in batch 2's night test). So every name
# both halves define is made local in Rust's: the third and fourth
# lines are the ones the first two did not have.
# The Rust objects also carry their LLVM bitcode (.llvmbc, .llvmcmd), for
# link-time optimisation by a linker that can do it; no linker here
# does, and it is most of their size, so it goes too.
LIBC_RUST_PRIVATE = --remove-section=.llvmbc --remove-section=.llvmcmd \
                    --regex --localize-symbol='^__[a-z]*tf[a-z]*[0-9]?$$' \
                    --localize-symbol='^(sqrt|rint|cbrt|hypot|fmin|fmax|fma|floor|ceil|trunc|round|exp|exp2|log|log2|log10|pow|sin|cos|tan|atan|atan2|fabs|copysign|fmod|ldexp|frexp|scalbn)[fl]?$$' \
                    --localize-symbol='^(a?(sin|cos|tan)h?|erfc?|expm1|log1p|fdim|[lt]gamma)f?(_r)?$$' \
                    --localize-symbol='^(lgammaf?_r|wcslen|__(mul|div)[sd]c3)$$'
# x86-64's libc.a has libc/c/mem.c's memcpy, memmove, memset, memcmp,
# bcmp and strlen (mem-fast-1): its SSE2, AVX2 and `rep movsb` ways in
# place of the support library's three `rep` instructions whatever the
# length, and its byte-at-a-time strlen (mem.c says why). The support
# library's are made local, as the maths names above are; mem.c is
# compiled -fno-builtin, so its loops are not made calls to themselves.
# The other CPUs keep the support library's (mem.c there is libc.so's
# word loops, no faster).
LIBC_MEM_X86          = mem
LIBC_RUST_PRIVATE_X86 = $(LIBC_RUST_PRIVATE) --localize-symbol='^(memcpy|memmove|memset|memcmp|bcmp|strlen)$$'
# The stack protector and stack probes (K26), for every C and C++ program
# and libc's own C:
#   -fstack-protector-strong   a function with an array, or a local whose
#                              address is taken, checks a copy of
#                              __stack_chk_guard (libc/src/stack.rs) before
#                              it returns, and ends the program if an
#                              overflow has written over it
#   -fstack-clash-protection   a frame bigger than a page is entered a page
#                              at a time, each touched, so the guard page
#                              under a stack is hit, not stepped over.
#                              clang takes it only for the systems it
#                              knows (Linux, ...), so it goes straight to
#                              the compiler proper (-Xclang), where it
#                              works for every target.
TAAJ_STACK_FLAGS = -fstack-protector-strong -Xclang -fstack-clash-protection
# Freestanding: no host headers or libraries, only libc/include and the
# compiler's own (stddef.h, stdarg.h). Floating point in the FPU and
# SSE registers, which the kernel saves for each thread on every switch
# (journal entry 069).
# Position-independent (aslr-c-1, K25's last part): -fPIE, linked -pie
# with no dynamic linker, so the program carries its own relocations -
# R_*_RELATIVE only, which the kernel's loader applies as it puts the
# program at a random place (as the Rust programs have been since K25).
# -z text: a relocation in code would be refused at the link, never
# made writable. C++ and LLVM (TAAJ_CXX_BASE, TAAJ_LLVM_*) stay linked
# at 4 MiB for now; they link libc.a, position-independent too, which
# works either way.
TAAJ_PIE_LDFLAGS = -pie --no-dynamic-linker -z text
# -fno-ident: no ".comment" naming the compiler. TheTaaJ's own clang
# says "TheTaaJ clang version 23.1.5", the host's "clang version
# 23.1.5": the same code in objects of different bytes, so libc.a and
# the C programs built on TheTaaJ (J97, selfbuild-2) could never equal
# make's. The bootloader's GCC_FLAGS have it since selfbuild-3. The
# section is never loaded: no program behaves differently.
TAAJ_CFLAGS  = --target=x86_64-unknown-none-elf -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding -fno-ident \
               $(TAAJ_STACK_FLAGS) -fPIE -mno-red-zone \
               -nostdlibinc -isystem $(LIBC_DIR)/include
# A program linked at user.ld's fixed address instead, ET_EXEC with an
# empty PT_DYNAMIC as every C program was before aslr-c-1: only for the
# imaged tests' chello, whose copy chello-interp is made by turning that
# empty header into a PT_INTERP (imaged refuses a position-independent
# program naming an interpreter; imaged-fix-1).
TAAJ_FIXED_LDFLAGS = -static -nostdlib --gc-sections -s -T user/user.ld
TAAJ_LDFLAGS = $(TAAJ_FIXED_LDFLAGS) $(TAAJ_PIE_LDFLAGS)
# In EXPECT_C, what the background programs print (cfloat's lines, and
# cprimes' answers, which check-boot.sh counts) is matched anywhere in a
# line, not only at its start: a background program can print while the
# test is still typing, and the typed echo then comes first in the line -
# as on any terminal. Under KVM this happens every time.
ifeq ($(HAVE_CC),yes)
C_PROGRAMS   = chello cmem cprint cfile cstdio cwords cask cprimes cnet cfloat clib cexec ccrypto ckeys ctty less sh $(C_TOOLS)
# The exec that keeps the pid (J57): cexec tries an exec that fails, then
# execs itself, and the new program checks the pid, the close-on-exec
# end closed, the other end open, the mask and the ignored signal kept
# ("cexec: N checks, all passed" in EXPECT_C; its manifest gives it init).
# Then standard input across the exec (J57's last part, j57-7): `cexec
# typed` execs itself, and the next self reads the line typed next
# ("hello keys") - the keyboard handed on; with 0 closed or close-on-exec
# it has none, and after a pipe it reads the pipe, not as a terminal -
# or nothing, when 0 is close-on-exec. And `echo piped | cexec`: the
# pipe, the descriptors channel and the ticket in one exec request.
# df (K227): each volume's size and room, through statvfs - not among
# C_TOOLS, which are held to GNU's output byte for byte.
C_PROGRAMS  += df
# A C program's heap made of swap with TAAJ_HEAP=swap (K208): heapswapc,
# for heapswap64-test.
C_PROGRAMS  += heapswapc
# mmap of a big file through the file service's paged objects (J79, J29
# part 2): mmappaged, for paged64-test.
C_PROGRAMS  += mmappaged
# Code made at run time (jit-1): jitcheck, given the jit handle by its
# manifest, and jitdeny - the same program with no manifest - for
# jit64-test and aarch64-jit-test.
C_PROGRAMS  += jitcheck jitdeny
# build-code (k261-macros-2): codeload, given it by its manifest, starts
# codecheck (linked with libc.so), which loads an unsigned library - for
# imaged64-test and aarch64-imaged-test.
C_PROGRAMS  += codeload
# termios (J85): ctty finds the terminal as its shell left it, makes it
# raw, and reads three keys - Ctrl+C among them, a key there and not a
# signal - once it says it is raw (see:), and puts the mode back.
CTTY_KEYS    = c t t y ret see:ctty:,raw a ctrl-c tab ~ $(CTTY_CC_KEYS)
# termios's special characters, and VMIN and VTIME (K45, k45-tty-1):
# `ctty cc` says each step once the terminal is in its mode (see:), and
# the keys are typed then - nothing for VMIN 0 VTIME 5, x y z for VMIN
# 3, Ctrl+C (a key) then ^X (VINTR), ^X (VQUIT), Ctrl+Z (VSUSP off), two
# lines with '#' as VERASE and '@' as VKILL, a half line and the end
# with ^E as VEOF (Ctrl+D ending nothing; last: TheTaaJ's shell ends the
# keyboard for good at the end of input); and the review's: a key
# there at a VMIN 0 VTIME 0 read's first try, '#' as VERASE and VEOF
# erasing, ^H as VKILL with DEL as VERASE, Ctrl+W no key without IEXTEN.
# Then `ctty group` (with programs): posix_spawn's SETPGROUP, a sibling
# in a leader's group, killpg reaching both, and the review's group
# checks. Then `ctty stop`: Ctrl+Z, `fg`, and the program's raw mode and
# VINTR ^X still there. The second review's: BS still erasing with VMIN
# 8, and `ctty giveback` (with programs: an exec reads the program's
# file and asks init) - one byte of a line read, then an exec that reads
# the rest. The third review's: `ctty inject`, a give-back of bytes the
# shell never sent (a line for the prompt, and one too long) refused -
# from the foreground, and from a job sent to the background - and
# `ctty failexec`, an exec that fails, the program reading on. The
# fifth's: `ctty guess`, a guess at what the image before an exec read,
# refused. Typed on
# the PC's screen (term) in boot64-test
# and at the serial port in aarch64-keys-test: both line disciplines.
CTTY_CC_KEYS = c t t y spc c c ret see:ctty:,vmin,3,-,type x y z see:ctty:,intr,^X,-,type ctrl-c see:now,ctrl-x ctrl-x \
               see:ctty:,quit,^X,-,type ctrl-x see:ctty:,susp,off,-,type ctrl-z \
               see:ctty:,erase,and,kill a b shift-3 c ret x shift-2 y ret \
               see:ctty:,poll,-,type p see:ctty:,erase,before,eof a b shift-3 c ret see:ctty:,kill,^H a b ctrl-h c ret \
               see:ctty:,no,iexten a b spc c d ctrl-w ret see:ctty:,vmin,bs a b ctrl-h c ret see:ctty:,eof,^E,-,type a ctrl-d b ctrl-e ctrl-e see:ctty:,cc:,put,back \
               w i t h spc p r o g r a m s spc c t t y spc g r o u p ret see:checks, \
               c t t y spc s t o p ret see:ctty:,stop,-,type ctrl-z see:SIGTSTP,to f g ret see:in,the,foreground q ctrl-x see:ctty:,stop:,all \
               w i t h spc p r o g r a m s spc c t t y spc g i v e b a c k ret see:ctty:,giveback,-,type x y z ret see:ctty:,giveback: \
               c t t y spc i n j e c t ret see:ctty:,inject:,sent \
               c t t y spc i n j e c t spc l a t e ret see:ctty:,inject,-,waiting ctrl-z see:SIGTSTP,to b g ret see:inject:,sent,late \
               c t t y spc f a i l e x e c ret see:ctty:,failexec,-,type,a,line a b c ret see:type,another d ret see:failexec:,bc \
               w i t h spc p r o g r a m s spc c t t y spc g u e s s ret see:ctty:,guess,-,type a b c ret see:ctty:,guess:,sent
# The pager (J48): the first screen of `long`, a search for "150", the
# end (G), q - each key once the screen before it is drawn (see:).
LESS_KEYS    = l e s s spc l o n g ret see:less:,long:,lines,1- slash 1 5 0 ret see:lines,150- shift-g see:(END) q ~
# The shell's language where it needs the sh program (J82): a compound
# command after a | runs beside the program before it, and a builtin in
# the background runs beside the shell - each as /bin/sh. And a script's
# jobs, as at the keyboard (J84): `&`, `$!`, `wait` for one process, for
# a failed one, for one that is not a job, and for all; `jobs` then
# empty. The line typed:
#   sh -c 'echo a > j1 & j=$!; false & wait $j; echo waited $?; wait $!;
#     echo bgstatus $?; wait 99999; echo unknown $?; wait; jobs;
#     echo jobs $(cat j1)'
# And `.` in the sh program (J82, dot-sh-1): a script read into the
# shell from the current directory sets its variable; a missing one is
# said, and fails:
#   echo x=dotted > dotf; sh -c '. ./dotf; echo dot $x'
#   sh -c '. ./nodot' || echo nodot failed
SH_KEYS      = e c h o spc p i p e d spc shift-backslash spc w h i l e spc r e a d spc w semicolon spc d o spc e c h o spc shift-apostrophe g o t spc shift-4 w shift-apostrophe semicolon spc d o n e ret \
               e c h o spc b g e c h o spc shift-dot spc b g h i spc shift-7 spc w a i t semicolon spc c a t spc b g h i ret \
               s h spc minus c spc apostrophe e c h o spc a spc shift-dot spc j 1 spc shift-7 spc j equal shift-4 shift-1 semicolon spc f a l s e spc shift-7 spc w a i t spc shift-4 j semicolon spc e c h o spc w a i t e d spc shift-4 shift-slash semicolon spc w a i t spc shift-4 shift-1 semicolon spc e c h o spc b g s t a t u s spc shift-4 shift-slash semicolon spc w a i t spc 9 9 9 9 9 semicolon spc e c h o spc u n k n o w n spc shift-4 shift-slash semicolon spc w a i t semicolon spc j o b s semicolon spc e c h o spc j o b s spc shift-4 shift-9 c a t spc j 1 shift-0 apostrophe ret \
               e c h o spc x equal d o t t e d spc shift-dot spc d o t f semicolon spc s h spc minus c spc apostrophe dot spc dot slash d o t f semicolon spc e c h o spc d o t spc shift-4 x apostrophe ret \
               s h spc minus c spc apostrophe dot spc dot slash n o d o t apostrophe spc shift-backslash shift-backslash spc e c h o spc n o d o t spc f a i l e d ret
# The everyday tools (J47), in C against this C library: on every disk.
C_TOOLS      = head tail sort grep find diff xargs sed tar awk patch
ROOT_FILES   = 4
C_KEYS       = $(SH_KEYS) $(CTTY_KEYS) $(LESS_KEYS) c h e l l o ret c h e l l o spc o n e spc shift-apostrophe t w o spc w o r d s shift-apostrophe ret c h e l l o spc f a i l ret c h e l l o spc e x i t ret c h e l l o spc f l o a t ret w i t h spc f i l e s spc c f i l e spc c h e c k ret c f i l e spc c a t spc w e l c o m e ret w i t h spc r e a d o n l y spc c f i l e spc c a t spc n o f i l e spc w e l c o m e ret w i t h spc r e a d o n l y spc c f i l e spc w r i t e spc c n o spc x ret w i t h spc f i l e s spc c f i l e spc w r i t e spc c n o t e spc m a d e spc b y spc c ret w i t h spc r e a d o n l y spc c f i l e spc c a t spc l o n g spc shift-dot spc c l o n g ret c f i l e spc c a t spc shift-comma spc l o n g spc shift-dot spc c l o n g 2 ret c f i l e ret c a s k ret a d a ret 4 0 ret x ret 2 ret ctrl-d c a s k spc o n e ret f i r s t ret e c h o spc a f t e r ret e c h o spc a d a spc shift-dot spc w h o ret c a s k spc o n e spc shift-comma spc w h o ret c a t spc l o n g spc shift-backslash spc c w o r d s spc minus n spc 3 ret w i t h spc r e a d o n l y spc c w o r d s spc minus n spc 2 5 spc slash b i n slash c w o r d s spc l o n g spc shift-dot spc c w 1 ret c w o r d s spc minus n spc 5 spc shift-comma spc l o n g spc shift-dot spc c w 2 ret c w o r d s spc l o n g ret c w o r d s spc minus n spc n o n e ret c w o r d s spc minus x ret w i t h spc f i l e s spc c s t d i o spc c h e c k ret c s t d i o spc l i n e s spc w e l c o m e ret c s t d i o spc l i n e s spc shift-comma spc w e l c o m e ret w i t h spc r e a d o n l y spc c s t d i o spc l i n e s spc l o n g spc shift-dot spc c n u m ret w i t h spc f i l e s spc c s t d i o spc c o p y spc l o n g spc c c o p y ret c s t d i o spc o r d e r ret c s t d i o spc e n d spc shift-dot spc c e n d ret c s t d i o spc l o s t spc shift-dot spc c l o s t ret c s t d i o spc e n d ret c s t d i o ret c p r i n t spc o n e spc shift-apostrophe t w o spc w o r d s shift-apostrophe ret c p r i n t spc l o n g spc shift-backslash spc w c ret c p r i n t spc shift-dot spc p o u t ret c m e m ret c m e m spc s o r t spc p e a r spc a p p l e spc f i g spc a p p l e ret c m e m spc h u g e ret c m e m spc t w i c e ret c h e l l o spc e r r spc shift-dot spc c e r r ret c h e l l o spc a spc b spc shift-dot spc c o u t ret c h e l l o spc x spc shift-backslash spc w c ret w i t h spc p r o g r a m s spc c l i b ret ~~ c l i b spc a s s e r t ret c l i b spc s m a s h ret c e x e c ret e c h o spc p i p e d spc shift-backslash spc c e x e c ret c e x e c spc t y p e d ret h e l l o spc k e y s ret c e x e c spc t y p e d spc c l o s e ret c e x e c spc t y p e d spc c l o e x e c ret e c h o spc p i p e d spc shift-backslash spc c e x e c spc t y p e d ret e c h o spc p i p e d spc shift-backslash spc c e x e c spc t y p e d spc c l o e x e c ret c c r y p t o ret c p r i m e s spc 1 0 0 ret ~~ c p r i m e s spc $(call spell-keys,$(CPRIMES_LIMIT)) spc shift-7 ret c p r i m e s spc $(call spell-keys,$(CPRIMES_LIMIT)) spc shift-7 ret c p r i m e s spc $(call spell-keys,$(CPRIMES_LIMIT)) spc shift-7 ret c p r i m e s spc $(call spell-keys,$(CPRIMES_LIMIT)) spc shift-7 ret c f l o a t spc 1 spc shift-7 ret c f l o a t spc 2 spc shift-7 ret c f l o a t spc 3 spc shift-7 ret c f l o a t spc 4 spc shift-7 ret t i m e spc w a i t ret ~~
EXPECT_C     = ;^got piped\s*$$;^bgecho\s*$$;^waited 0\s*$$;^bgstatus 1\s*$$;^unknown 127\s*$$;^jobs a\s*$$;^dot dotted\s*$$;\.: \./nodot: ;^nodot failed\s*$$;^ctty: a terminal: in 1 out 1 err 1\s*$$;^ctty: size [0-9]+ [0-9]+\s*$$;^ctty: found: canonical echo signals\s*$$;^ctty: keys 61 03 09\s*$$;^ctty: back: canonical echo signals\s*$$;ctty: tcgetattr: VMIN 0 VTIME 5 given back;ctty: vtime: 0 bytes, timed out;ctty: vmin: 3 bytes 78 79 7a;ctty: intr: key 03 - now ctrl-x;ctty: intr: SIGINT from \^X;ctty: quit: SIGQUIT from \^X;ctty: susp off: key 1a;ctty: erase and kill: ac \| y;ctty: poll: 1 byte at the first read;ctty: erase before eof: ac;ctty: kill \^H, erase DEL: c;ctty: no iexten: ab cd;ctty: vmin bs: ac;ctty: eof \^E: ab, then the end;ctty: cc: all passed;ctty: group: [0-9]+ checks, all passed;ctty: stop: back - raw, key 71;ctty: stop: SIGINT from \^X;ctty: stop: all passed;ctty: giveback: yz;ctty: inject: sent;job 0: a give-back of more than 4096 bytes refused;job 0: a give-back of 14 bytes refused - not what was sent it;ctty: inject: sent late;job [1-9][0-9]*: a give-back of 14 bytes refused;ctty: failexec: bc, then d;ctty: guess: sent;job 0: a give-back of 2 bytes refused - not what was sent it;less: long: lines 1-[0-9]+ of 300;less: long: lines 150-[0-9]+ of 300;less: long: lines [0-9]+-300 of 300 \(END\);^Hello from C;^argc 1\s*$$;^argc 3\s*$$;^argv\[1\] one\s*$$;^argv\[2\] two words\s*$$;^chello exited with code 3;^chello exited with code 4;^7.0 / 2 \* 4 = 14\s*$$;^chello: this line is on standard error;^files: 49 checks, all passed;^cfile: welcome: this program was not given that;^cfile: nofile: no such file or directory;^cno: the files are read-only here;^cnote: 10 bytes;^usage: cfile cat;^hello, ada \(typed\);^cask: not a number: x;^total: 42;^one line: first \(typed\);^after\s*$$;^one line: ada \(from a file or another program\);^ +301  300\s*$$;^ +300  line\s*$$;^1200 words, 302 different;^cwords: long: this program was not given that;^0 words, 0 different;^cwords: -n needs a number from 1 up, not .none.;^usage: cwords \[-n COUNT\];^streams: 52 checks, all passed;^cstdio: welcome: this program was not given that;^   1  Hello from the host;^ccopy: 4692 bytes;^write was called second - printf was called first\s*$$;^no new line, and still here;^usage: cstdio lines;^printf: 42 -7 ff 0X2A \[   hi\] \[hi   \] \[00042\] x 100.\s*$$;^sizes: 18446744073709551615 -9223372036854775808\s*$$;^printf returned 6\s*$$;^snprintf: wanted 12, kept <hello, >;^argument 2 of 2: two words\s*$$;^puts: a line of its own\s*$$;^fputs and putchar\s*$$;^cprint: 9 lines went to standard output;^cprint: 7 lines went to standard output;^1 line, 1 word, 601 bytes;^strings: 28 checks, all passed;^memory: 23 checks, all passed;^apple apple fig pear\s*$$;^cmem: no memory for a terabyte;^cmem exited with code 1;^malloc: free or realloc of a block already freed;^cmem was ended by signal 6 \(SIGABRT\);^3 lines, 7 words, 30 bytes;^library: [0-9]+ checks, all passed;clibshared: its shared object let go: [0-9][0-9]?[0-9]? of its [0-9][0-9][0-9][0-9]+ pages read;^library: atexit ran its handlers, newest first;^library: this program.s code was put at random;\[clib:[0-9]+\] error: syslog says: no such file or directory;^libc/programs/clib.c:[0-9]+: main: assertion failed: number == 2;^clib was ended by signal 6 \(SIGABRT\);^stack protector: a function's stack frame was overwritten \(stack smashing\);^crypto: [0-9]+ checks, all passed;^cexec: [0-9]+ checks, all passed;^cexec: [0-9]+ checks, all passed, after a pipe\s*$$;^cexec typed \(kept\): a terminal 1, read: hello keys\s*$$;^cexec typed \(close\): a terminal 0, no input\s*$$;^cexec typed \(cloexec\): a terminal 0, no input\s*$$;^cexec typed \(kept after a pipe\): a terminal 0, read: piped\s*$$;^cexec typed \(cloexec after a pipe\): a terminal 0, no input\s*$$;^cprimes: 25 primes below 100\s*$$;^\[4\] cprimes $(CPRIMES_LIMIT);cfloat 1: 30000000 rounds, 0 wrong;cfloat 2: 30000000 rounds, 0 wrong;cfloat 3: 30000000 rounds, 0 wrong;cfloat 4: 30000000 rounds, 0 wrong;^took [0-9]+\.[0-9][0-9] s; the 4 CPUs worked for [0-9]+\.[0-9][0-9] s in all
else
C_PROGRAMS   =
ROOT_FILES   = 4
C_KEYS       =
EXPECT_C     =
endif

# After F12's crash, logd writes the crash report (K138) - see: waits
# until it says it has written the crashed driver's, before the first
# `ps` counts channels: a write still under way holds one, and the two
# counts must match (K75's entry 171, bug 4). Its report comes after
# those of the programs the kernel's self-tests crash at boot, in the
# order logd writes them. The keyboard's driver is kbd on a PC, serial
# on AArch64 (aarch64-keys-test sets it).
CRASHED_DRIVER = kbd
# The terminal's crash (K115): where the terminal is a program of its
# own, `term`. Not on AArch64's serial terminal, whose driver is keyboard
# and screen in one (aarch64-keys-test empties both). see: waits for the
# new terminal, so that what is typed next goes to its window.
# Since term-4 with a second tab open (Ctrl+Shift+T), whose text is kept
# too: the restarted terminal puts its text back; Ctrl+Shift+W then
# closes it. Since k271-crash-1 its shell is kept too (left with init,
# taken back): the line typed in it after the crash is the same shell
# process's as the one before (check-boot.sh compares them). Since
# m8-small-1 its line discipline too: half that line is typed before the
# crash, at the shell's prompt (its line editor's raw mode, kept), the
# rest after it. Since small-term-1 (K270) the tab's history past its
# slot in init's kept memory (about 90 KiB) is kept too, in memory of the
# terminal's own left with init: 4000 lines (about 240 KB) written in it
# before the crash come back whole.
TERMINAL_KEYS   = ctrl-shift-t see:pane,1,opened e c h o spc k e p t spc i n spc a spc t a b ret ~ \
                  i equal 0 semicolon spc w h i l e spc bracket_left spc shift-4 i spc minus l t spc 4 0 0 0 spc bracket_right semicolon spc d o spc e c h o spc h i s t o r y spc l i n e spc shift-4 i spc k e p t spc t h r o u g h spc a spc c r a s h spc o f spc t h e spc t e r m i n a l semicolon spc i equal shift-4 shift-9 shift-9 i shift-equal 1 shift-0 shift-0 semicolon spc d o n e ret ~~ \
                  e c h o spc s a m ctrl-pgup see:tab,1,of,2 \
                  d i s p l a y spc c r a s h spc t e r m i n a l ret see:was,kept: see:pane,1,put,back \
                  ctrl-pgdn next:tab,2,of,2 e spc s h e l l ret ~ ctrl-shift-w see:pane,1,closed e c h o spc a f t e r ret ~
# `stty size` (K44): the terminal's rows and columns - term's on the PC
# (24 71 on 1024x768 beside the desktop's icons, 24 80 on 1280x800:
# ui-polish-1's 80x24 at most), the serial driver's 80 by 24 on AArch64
# (aarch64-keys-test).
EXPECT_SIZE     = ^(24 71|24 80)\s*$$
EXPECT_TERMINAL = \[shell\] line: .echo kept in a tab.;\[term\] asked to crash;\[init\] term ended with code -2 - restarting it;\[term\] the first pane.s line discipline was kept: mode 0x[0-9a-f]+, [0-9]+ bytes typed;\[term\] the text on the screen was kept: [0-9]+ lines shown again;\[term\] 1 more panes were kept through the crash: 1 with their shells, a new shell asked for 0;\[term\] window [0-9]+: pane 1.s line discipline was kept: mode 0xc, 0 bytes typed;\[term\] window [0-9]+: pane 1.s history came back from init: ([2-9][0-9]{5}|[0-9]{7,}) bytes \(its slot holds [0-9]+; [1-9][0-9]{3,} older rows from its room\);\[term\] window [0-9]+: pane 1 put back, its text kept \([1-9][0-9]* bytes\), its shell kept;\[shell\] line: .echo same shell.;\[term\] window [0-9]+: pane 1 closed;^after\s*$$
# The shell's language (J82, libc/src/sh.rs at the keyboard): $(...)
# and variables, a for loop, $? of a command not there, a wildcard, an
# if, and Ctrl+C stopping a loop of builtins - none of which starts the
# sh program (C_KEYS has those that do).
LANGUAGE_KEYS = x equal shift-4 shift-9 e c h o spc i n n e r shift-0 semicolon spc e c h o spc shift-apostrophe g o t spc shift-4 x shift-apostrophe ret \
                f o r spc f spc i n spc a spc b semicolon spc d o spc e c h o spc shift-apostrophe l o o p spc shift-4 f shift-apostrophe semicolon spc d o n e ret \
                n o s u c h 3 semicolon spc e c h o spc shift-apostrophe s t a t u s spc shift-4 shift-slash shift-apostrophe ret \
                e c h o spc w e l c shift-8 ret \
                i f spc c a t spc n o f i l e 2 semicolon spc t h e n spc e c h o spc y e s semicolon spc e l s e spc e c h o spc shift-apostrophe n o spc f i l e shift-apostrophe semicolon spc f i ret \
                w h i l e spc shift-semicolon semicolon spc d o spc shift-semicolon semicolon spc d o n e ret ~ ctrl-c ~ \
                e c h o spc a f t e r spc s t o p ret \
                shift-p shift-s 1 equal apostrophe bracket_left shift-4 x shift-semicolon shift-4 shift-9 shift-9 2 shift-equal 3 shift-0 shift-0 bracket_right shift-dot spc apostrophe ret \
                x equal apostrophe shift-4 shift-9 e c h o spc n o shift-0 apostrophe ret \
                u n s e t spc shift-p shift-s 1 ret \
                $(REDIRECT_KEYS)
# J82's redirections and here-documents at the keyboard (j82-shell-1):
#   cat nofile4 2> err4; echo "errs $(cat err4)"       a program's errors to a file
#   x=$(cat nofile5 2>&1); echo "got $x"               2>&1 into $(...)
#   echo one 2>>err6 >&2; echo two 2>>err6 >&2; echo e6 $(cat err6)
#                                                      2>>, then >&2 to it (order)
#   cat nofile7 2>&1 > out7; echo "o7 [$(cat out7)]"   2>&1 first: the errors to the screen
#   cat nofile10 2>&1 | cat > p10; echo "p10 $(cat p10)"   2>&1 into a pipe
#   cd /nowhere8 2> err8; echo "e8 $(cat err8)"        a builtin's complaint to a file
#   cat nofile9 3> x9                                  refused, and nothing made:
#   cat x9; rm err4 err6 out7 p10 err8
#   X=doc; cat <<END / hello $X / END                  a here-document, expanded
#   cat <<'END' / raw $X / END                         quoted: not
#   read v <<E; echo "read $v" / in here / E           a builtin reads one
# (<<- is not typed: Tab at the prompt completes; lineedit's host tests
# have it.)
REDIRECT_KEYS = c a t spc n o f i l e 4 spc 2 shift-dot spc e r r 4 semicolon spc e c h o spc shift-apostrophe e r r s spc shift-4 shift-9 c a t spc e r r 4 shift-0 shift-apostrophe ret \
                x equal shift-4 shift-9 c a t spc n o f i l e 5 spc 2 shift-dot shift-7 1 shift-0 semicolon spc e c h o spc shift-apostrophe g o t spc shift-4 x shift-apostrophe ret \
                e c h o spc o n e spc 2 shift-dot shift-dot e r r 6 spc shift-dot shift-7 2 semicolon spc e c h o spc t w o spc 2 shift-dot shift-dot e r r 6 spc shift-dot shift-7 2 semicolon spc e c h o spc e 6 spc shift-4 shift-9 c a t spc e r r 6 shift-0 ret \
                c a t spc n o f i l e 7 spc 2 shift-dot shift-7 1 spc shift-dot spc o u t 7 semicolon spc e c h o spc shift-apostrophe o 7 spc bracket_left shift-4 shift-9 c a t spc o u t 7 shift-0 bracket_right shift-apostrophe ret \
                c a t spc n o f i l e 1 0 spc 2 shift-dot shift-7 1 spc shift-backslash spc c a t spc shift-dot spc p 1 0 semicolon spc e c h o spc shift-apostrophe p 1 0 spc shift-4 shift-9 c a t spc p 1 0 shift-0 shift-apostrophe ret \
                c d spc slash n o w h e r e 8 spc 2 shift-dot spc e r r 8 semicolon spc e c h o spc shift-apostrophe e 8 spc shift-4 shift-9 c a t spc e r r 8 shift-0 shift-apostrophe ret \
                c a t spc n o f i l e 9 spc 3 shift-dot spc x 9 ret \
                c a t spc x 9 semicolon spc r m spc e r r 4 spc e r r 6 spc o u t 7 spc p 1 0 spc e r r 8 ret \
                shift-x equal d o c semicolon spc c a t spc shift-comma shift-comma shift-e shift-n shift-d ret \
                h e l l o spc shift-4 shift-x ret \
                shift-e shift-n shift-d ret \
                c a t spc shift-comma shift-comma apostrophe shift-e shift-n shift-d apostrophe ret \
                r a w spc shift-4 shift-x ret \
                shift-e shift-n shift-d ret \
                r e a d spc v spc shift-comma shift-comma shift-e semicolon spc e c h o spc shift-apostrophe r e a d spc shift-4 v shift-apostrophe ret \
                i n spc h e r e ret \
                shift-e ret
EXPECT_REDIRECT = ^errs cat: nofile4: no such file;^got cat: nofile5: no such file;^e6 one two\s*$$;^o7 \[\]\s*$$;^p10 cat: nofile10: no such file;^e8 cd: /nowhere8: ;^3> FILE: not at the keyboard;^cat: x9: no such file;^hello doc\s*$$;^raw .X\s*$$;^read in here\s*$$
# shell-8: PS1's $VARIABLES and $((...)) expanded at each prompt - once:
# X holding "$(echo no)" is shown as it is, not run.
# No " in an EXPECT_: the recipes pass EXPECT="$(TEST_EXPECT)", and one would
# end that string. `.` stands for a quote here, and for a `$` in the text.
EXPECT_LANGUAGE = \[shell\] the prompt, expanded: .\[inner:5\]> .;\[shell\] the prompt, expanded: .\[.\(echo no\):5\]> .;^got inner\s*$$;^loop a\s*$$;^loop b\s*$$;^unknown command: nosuch3;^status 127\s*$$;^welcome\s*$$;^cat: nofile2: no such file;^no file\s*$$;^stopped \(Ctrl\+C\);^after stop\s*$$;$(EXPECT_REDIRECT)
# J83: the line edited at the prompt. Each check's output is its own, as
# the expectations are looked for anywhere in the log: the line before,
# taken back with Up and changed ("histtwo"); a letter put in where the
# arrows took the cursor ("arrowok"); Home ("started"); Ctrl+R finding
# the older of two lines, then changed ("histonesr"); Tab filling in a
# file's name, then listing the two that start so (the list is on the
# screen; the log has "[shell] Tab listed 2 names: ...");
# Tab filling in a command's name ("cmdtab"); words: Ctrl+Left, Alt+B,
# Ctrl+Right and Alt+F each taking the cursor to where a letter goes in
# ("wm b d" becomes "wm abc de" - through the keyboard's driver, which
# sends Ctrl and Alt with them since word-move); Ctrl+Backspace taking
# "xyz" back and Ctrl+Delete the next "xyz" ("wd k q", lineedit-words).
EDIT_KEYS     = e c h o spc h i s t o n e ret \
                up backspace backspace backspace t w o ret \
                e c h o spc a r r o o k left left w ret \
                e c h o spc w m spc b spc d ctrl-left alt-b a ctrl-right c alt-f e ret \
                e c h o spc w d spc x y z ctrl-backspace k spc x y z spc q ctrl-left ctrl-left ctrl-delete ret \
                c h o spc s t a r t e d home e ret \
                ctrl-r h i s t o end s r ret \
                w r i t e spc t a b f i l e q spc a ret w r i t e spc t a b f i l e z spc a ret \
                e c h o spc t a b f tab tab q ret \
                e c h tab spc c m d t a b ret \
                r m spc t a b f i l e q spc t a b f i l e z ret \
                h e l p spc l e s s ret h e l p spc n o s u c h ret
EXPECT_EDIT   = ^histone\s*$$;^histtwo\s*$$;^arrowok\s*$$;^wm abc de\s*$$;^wd k q\s*$$;^started\s*$$;^histonesr\s*$$;\[shell\] Tab listed 2 names: tabfileq tabfilez\s*$$;^tabfileq\s*$$;^cmdtab\s*$$;^less FILE, COMMAND \| less ;^help: nothing on nosuch - help lists the names
TEST_KEYS    = f12 / see:-$(CRASHED_DRIVER)- shift-h i spc t h e r x backspace e ret \
               p s ret m e m ret r u n spc h e l l o ret r u n spc p e e k ret \
               w r i t e spc n o t e s spc h e l l o ret \
               a p p e n d spc n o t e s spc w o r l d ret \
               c a t spc n o t e s ret l s ret \
               r m spc n o t e s ret c a t spc n o t e s ret \
               c a t spc w e l c o m e ret w r i t e spc s a v e d spc k e p t ret \
               c a t spc s a v e d spc w e l c o m e ret r u n spc c a t ret e c h o e d ret ctrl-d \
               r m spc n o t e s spc s a v e d 2 ret w r i t e spc o n l y ret \
               r u n spc p r i m e s ret r u n spc w e l c o m e ret r u n spc b r o k e n ret \
               r u n spc n o t h i n g ret \
               l s spc d o c s ret c a t spc d o c s slash r e a d m e ret \
               m k d i r spc d o c s slash d e e p spc w o r k ret \
               w r i t e spc d o c s slash d e e p slash n o t e spc n e s t e d ret \
               l s spc d o c s spc d o c s slash d e e p ret \
               r m spc d o c s ret m k d i r spc d o c s ret c a t spc d o c s ret \
               w r i t e spc w e l c o m e slash x spc y ret \
               r m spc w o r k ret l s spc w o r k ret t o o l s slash g i v e n ret \
               p w d ret c d spc d o c s ret p w d ret \
               w r i t e spc h e r e spc i n s i d e ret l s ret \
               c d spc d e e p ret p w d ret c a t spc dot dot slash h e r e ret \
               a p p e n d spc slash d o c s slash h e r e spc m o r e ret \
               c d spc dot dot slash dot dot slash t o o l s ret dot slash g i v e n ret \
               w i t h spc f i l e s spc g i v e n ret \
               c d spc slash w e l c o m e ret c d spc n o w h e r e ret c d spc a spc b ret \
               m k d i r spc g o n e ret c d spc g o n e ret r m spc dot dot slash g o n e ret l s ret \
               c d spc dot dot slash dot dot slash dot dot ret p w d ret \
               w r i t e spc r o o t e d spc y e s ret \
               c d spc t o o l s ret c d ret w r i t e spc h o m e spc y e s ret \
               m v spc h o m e spc h o u s e ret c a t spc h o u s e ret \
               m v spc h o u s e spc d o c s ret l s spc d o c s slash h o u s e ret \
               c p spc w e l c o m e spc d o c s ret c p spc l o n g spc d o c s slash l o n g 2 ret \
               m v spc d o c s slash d e e p spc t o o l s ret c a t spc t o o l s slash d e e p slash n o t e ret \
               m v spc t o o l s slash d e e p spc d o c s slash d e e p ret \
               m v spc d o c s spc d o c s ret m v spc d o c s spc r o o t e d ret m v spc n o n e spc x ret \
               c p spc d o c s spc x ret c p spc r o o t e d spc w e l c o m e ret m v spc o n e ret \
               w i t h spc r e a d o n l y spc m v spc r o o t e d spc x ret \
               c d spc d o c s ret m v spc h o u s e spc dot dot slash c o t t a g e ret c d ret \
               w r i t e spc b a r n spc h a y ret l n spc b a r n spc h u t ret a p p e n d spc h u t spc t h a t c h e d ret \
               c a t spc b a r n ret r m spc b a r n ret a p p e n d spc h u t spc r o o f ret c a t spc h u t ret \
               l n spc d o c s spc h u t 2 ret l n spc h u t spc t m p slash h u t ret r m spc h u t ret c a t spc h u t ret \
               w r i t e spc q u o t e d spc shift-apostrophe t w o spc spc w o r d s shift-apostrophe ret \
               w r i t e spc p l a i n spc t w o spc spc w o r d s ret \
               m k d i r spc shift-apostrophe m y spc d o c s shift-apostrophe ret \
               w r i t e spc apostrophe m y spc d o c s slash a spc f i l e apostrophe spc x ret \
               c d spc m y backslash spc d o c s ret p w d ret l s ret c d ret \
               g i v e n spc apostrophe a spc b apostrophe spc c spc shift-apostrophe shift-apostrophe ret \
               e c h o spc a shift-apostrophe b spc c shift-apostrophe d ret \
               e c h o spc shift-apostrophe u n c l o s e d ret s t i l l shift-apostrophe ret e c h o spc e n d backslash ret i n g ret \
               e c h o spc f i r s t spc shift-dot spc o u t ret e c h o spc s e c o n d spc shift-dot shift-dot spc o u t ret \
               c a t spc o u t ret l s spc d o c s shift-dot l i s t ret w c spc shift-comma spc l i s t ret \
               w c spc l o n g ret w c spc shift-comma spc l o n g ret \
               c a t spc shift-comma spc l o n g spc shift-dot spc l o n g 3 ret \
               c a t spc b i n slash l s spc b i n slash l s spc shift-dot spc b i g ret c a t spc shift-comma spc b i g spc shift-dot spc b i g 2 ret \
               c a t spc w e l c o m e spc o u t spc shift-dot spc b o t h ret p s spc shift-dot spc p r o c s ret \
               e c h o spc shift-apostrophe a spc shift-dot spc b shift-apostrophe ret \
               w c spc shift-comma spc n o n e ret e c h o spc x spc shift-dot spc d o c s ret e c h o spc x spc shift-dot ret \
               c a t spc n o n e spc shift-dot spc e r r ret n o s u c h spc shift-dot spc e m p t y ret \
               c a t spc l o n g spc shift-backslash spc w c spc shift-dot spc p i p e d ret \
               c a t spc shift-comma spc l o n g spc shift-backslash spc w c spc shift-dot shift-dot spc p i p e d ret \
               c a t spc b i n slash l s spc b i n slash l s spc shift-backslash spc c a t spc shift-backslash spc c a t spc shift-dot spc b i g 3 ret \
               e c h o spc o n e spc t w o spc t h r e e spc shift-backslash spc w c ret \
               t i m e spc c a t spc l o n g spc shift-backslash spc w c ret \
               y e s spc shift-backslash spc g i v e n spc x p i p e ret \
               e c h o spc shift-apostrophe p spc shift-backslash spc q shift-apostrophe ret \
               e c h o spc t w o spc w o r d s spc shift-backslash ret w c ret \
               l s spc shift-backslash spc n o s u c h 2 ret \
               l s spc shift-dot spc x spc shift-backslash spc w c ret \
               c a t spc b i n slash l s spc b i n slash l s spc shift-backslash spc c a t spc shift-dot spc b i g 4 spc shift-7 ret \
               f o r e v e r spc s l e e p spc shift-dot spc f l o g spc shift-7 ret \
               f o r e v e r spc y i e l d spc shift-7 ret \
               j o b s ret \
               k i l l spc 3 ret \
               k i l l spc 2 ret \
               k i l l spc 9 ret \
               f o r e v e r spc s l e e p spc shift-7 ret \
               j o b s ret \
               f g spc shift-5 shift-5 ret see:fg:,job ctrl-z ~ \
               j o b s ret \
               b g ret \
               j o b s ret \
               f g ret see:fg:,job ctrl-c ~ \
               f g ret \
               b g ret \
               k i l l spc shift-5 shift-slash z z ret \
               e c h o spc b g spc shift-backslash spc w c spc shift-dot spc b g c o u n t spc shift-7 ret \
               w a i t ret \
               j o b s ret \
               p s spc shift-7 ret \
               w r i t e spc b g f i l e spc b g m a d e spc shift-7 spc w a i t semicolon spc c a t spc b g f i l e ret \
               c a t spc shift-dot spc t t i n f ret ~ ctrl-z ~ b g ret ~ j o b s ret ~ f g ret ~ t t i n w o r d ret ctrl-d ~ \
               e c h o spc shift-apostrophe x spc shift-7 spc y shift-apostrophe ret \
               $(LANGUAGE_KEYS) \
               $(EDIT_KEYS) \
               $(C_KEYS) \
               $(KEYBOARD_KEYS) \
               $(SH1_KEYS) \
               s e r v i c e s ret \
               s e r v i c e s spc f i l e s ret \
               s e r v i c e s spc d i s k ret \
               c a t spc n o f i l e spc shift-backslash spc w c ret l s spc n o d i r spc shift-dot spc l s o u t ret \
               s e r v i c e s spc n o s u c h ret \
               r e g i s t r y spc c r a s h ret \
               s e r v i c e s spc f i l e s dot l o o k ret \
               s e r v i c e spc l i s t ret s e r v i c e spc s t o p spc d e v ret s e r v i c e spc s t a t u s spc d e v ret \
               s e r v i c e spc s t a r t spc d e v ret s e r v i c e spc s t o p spc r e g i s t r y ret s e r v i c e spc s t o p spc n o s u c h ret \
               w i t h spc f i l e s spc p o i s o n e d ret see:the,file,service,is,there \
               w i t h spc f i l e s spc s u r v i v e ret see:heard,of \
               s e t t i n g spc s e t spc t i m e dot z o n e spc u t c ret s e t t i n g spc g e t spc t i m e dot z o n e ret \
               s e t t i n g spc l i s t spc t i m e ret a u d i t ret \
               w i t h spc p r o g r a m s spc l o g c h e c k ret \
               w i t h spc p r o g r a m s spc p t y t e s t ret ~~ \
               w i t h spc p r o g r a m s spc a s k o f f ret \
               s e r v i c e spc r e s t a r t spc i n i t ret see:adopted s e r v i c e spc s t a t u s spc s h e l l ret \
               c a t spc w e l c o m e ret \
               w i t h spc r e a d o n l y spc m k d i r spc x ret \
               g i v e n spc a spc b ret w i t h spc f i l e s spc g i v e n ret w i t h ret \
               w i t h spc r e a d o n l y spc g i v e n ret \
               w i t h spc r e a d o n l y spc w r i t e spc s a v e d spc l o s t ret \
               w i t h spc r e a d o n l y spc r m spc s a v e d ret c a t spc s a v e d ret \
               f s spc s t a l l spc 6 ret l s ret ~ l s ret \
               d i s k spc s t a l l spc 6 ret w r i t e spc d u r i n g spc x ret r m spc d u r i n g ret ~ \
               $(HELD_KEYS) \
               d i s p l a y spc s t a l l spc 6 ret e c h o spc u n s e e n ret ~ \
               $(TERMINAL_KEYS) \
               s t t y spc s i z e ret ~ \
               s t t y spc r a w spc 3 ret see:reading,3,keys a tab ret ~ \
               f11 / e c h o spc k e y s ret ~ \
               d i s k ret d i s k spc r e a d spc 0 ret \
               d i s k spc w r i t e spc 5 spc o o p s ret d i s k spc r e a d spc 9 9 9 9 9 9 9 ret \
               d i s k spc c h e c k ret t i m e spc l s ret \
               f o r e v e r ret ctrl-c f o r e v e r spc w a i t ret ctrl-c \
               r u n spc f o r e v e r spc s l e e p ret ctrl-c \
               ~ o o p s ctrl-c p s ret \
               c a t spc l o n g ret c l e a r ret e c h o spc s c r e e n ret
TEST_TYPED   = Hi there
# What those commands must print (grep patterns, separated by ";").
# (Joined on one line: a continued line would start each pattern with a
# space.)
EXPECT_SHELL = \[logind\] ready: logging in over SSH;unknown command: Hi;  PID  NAME;init +running +[0-9]+\.[0-9]{3} s;^memory: [0-9]+ MiB used;^hello exited with code 42;^peek was killed
# (12 directories since users-system-1: /system, the packages in use, which ls is given - m4-all-1's first test64.)
# (13 since j67-taajfs-1: /efi, the EFI system partition, which ls is given to read - empty on a disk without one.)
EXPECT_FILES = \[fs\] ready: TaajFS on the disk;^notes: 6 bytes;^notes: 12 bytes;^hello\s*$$;^world\s*$$;^ +12  notes;^ +20  welcome;^ +dir  bin/;^ +dir  dev/;^ +dir  docs/;^ +dir  efi/;^ +dir  etc/;^ +dir  mnt/;^ +dir  packages/;^ +dir  proc/;^ +dir  share/;^ +dir  system/;^ +dir  tmp/;^ +dir  var/;^13 directories, $(ROOT_FILES) files, [0-9]+ bytes;^cat: notes: no such file;^cat exited with code 1;^kept\s*$$;^Hello from the host;^saved: 5 bytes
EXPECT_DISK  = \[blk\] virtio disk.*MSI-X;^disk: $(shell expr $(BOOT_TEST_DISK_BLOCKS) \* 8) sectors of 512 bytes \($(shell expr $(BOOT_TEST_DISK_BLOCKS) \* 4) KiB\);^0000  4a 41 46 53 .*JAFS;^disk: sector 5: the disk is read-only;^disk: sector 9999999: no such sector;^disk check: all 10 checks passed;^took [0-9]+\.[0-9][0-9] s;^line 300 of 300
# `broken` is primes' first 300 bytes. The kernel sees a program file
# as its memory object, whole pages: past the file's end it reads zeros.
# Up to 16 KiB pages primes' segments lie past the cut's last page, and
# the file is refused; in one 64 KiB page all of them fit, the file is
# started and killed at its first instruction (zeros). The kernel would
# need the file's length with the image to refuse it there - left
# (k161-pagesize-2's journal).
EXPECT_BROKEN = $(if $(filter 64k,$(A64_PAGES)),^broken was killed by the kernel,^error: broken is not a program)
EXPECT_RUN   = \[init\] started primes for the shell, from a file;^primes below 50: 2 3 5 7 11 13 17 19 23 29 31 37 41 43 47;^primes exited with code 0;^error: welcome is not a program;$(EXPECT_BROKEN);^error: no such program;\[init\] started ls for the shell, from a file;^cat exited with code 0;^rm: notes: no such file;^rm: saved2: no such file;^rm exited with code 1;^usage: write FILE TEXT;^write exited with code 2;$(EXPECT_GIVEN);$(EXPECT_WATCH);$(EXPECT_KILL)
EXPECT_DIRS  = ^ +23  readme;^1 file, 23 bytes;^Read me, from the host;^docs/deep/note: 7 bytes;^docs:;^ +dir  deep/;^1 directory, 1 file, 23 bytes;^docs/deep:;^ +7  note;^rm: docs: the directory is not empty;^mkdir: docs: there is already something with that name;^cat: docs: is a directory;^write: welcome/x: not a directory;^ls: work: no such file or directory;\[init\] started tools/given for the shell, from a file;^mkdir: x: the files are read-only here
EXPECT_CD    = ^/\s*$$;^/docs\s*$$;^here: 7 bytes;^1 directory, 2 files, 30 bytes;^/docs/deep\s*$$;^inside\s*$$;^/docs/here: 12 bytes;\[init\] started \./given for the shell, from a file;^given: started in /tools;^cd: /welcome: not a directory;^cd: nowhere: no such file or directory;^cd: too many arguments;^ls: \.: no such file or directory;^rooted: 4 bytes;^home: 4 bytes
EXPECT_MOVE  = ^thatched\s*$$;^roof\s*$$;^ln: docs as hut2: is a directory;^ln: hut as tmp/hut: not under the same mount;^cat: hut: no such file;^yes\s*$$;^ +4  docs/house;^docs/welcome: 20 bytes;^docs/long2: [0-9]+ bytes;^nested\s*$$;^mv: docs to docs/docs: a directory cannot be moved into itself;^mv: docs to rooted: not a directory;^mv: none to x: no such file or directory;^cp: docs: is a directory;^cp: welcome: there is already something with that name;^usage: mv FROM... TO;^mv: rooted to x: the files are read-only here
EXPECT_QUOTE = ^quoted: 11 bytes;^plain: 10 bytes;^my docs/a file: 2 bytes;^/my docs\s*$$;^ +2  a file;^given: arguments .a b. .c. ..\s*$$;^ab cd\s*$$;^unclosed\s*$$;^still\s*$$;^ending\s*$$
EXPECT_REDIR = ^first\s*$$;^second\s*$$;^6 lines, [0-9]+ words, [0-9]+ bytes;^long: 300 lines, 1200 words, 4692 bytes;^300 lines, 1200 words, 4692 bytes;^a > b\s*$$;^none: no such file or directory;^docs: is a directory;^syntax error: the end after .>., where a file should be;^unknown command: nosuch
EXPECT_GIVEN = ^given: the screen, no files;^given: arguments .a. .b.\s*$$;^given: the screen, and the files \([0-9]+ of them\), to read and to change;^given: the screen, and the files \([0-9]+ of them\), to read only;^usage: with files COMMAND, with readonly COMMAND;^write: saved: the files are read-only here;^rm: saved: the files are read-only here;\[fs\] asked to stall;^fs: the file service will answer nothing for 6 s;\[init\] fs has not answered for 4 s - stopping it;\[process\] [0-9]+ .fs. stopped: killed by request;\[init\] fs ended with code -1001 - restarting it
EXPECT_WATCH = \[blk\] asked to stall;\[init\] blk has not answered for 2 s - stopping it;\[init\] blk ended with code -1001 - restarting it;^during: 2 bytes;\[display\] asked to stall;\[init\] display has not answered for 2 s - stopping it;\[init\] display ended with code -1001 - restarting it;\[term\] the display was replaced: [0-9]+ lines shown again in window [0-9]+;\[display\] [0-9]+ key events from before the screen was set up taken, 0 lost;^unseen;$(EXPECT_TERMINAL);$(EXPECT_SIZE);^stty: reading 3 keys, raw;^raw: 61 \| 09 \| 0a;\[kbd\] F11: simulating a driver bug;\[init\] kbd has not answered for 2 s - stopping it;\[init\] kbd ended with code -1001 - restarting it;\[shell\] line: .echo keys.
EXPECT_KILL  = ^forever: spin until stopped;^forever: wait until stopped;^forever: sleep until stopped;\[process\] [0-9]+ .forever. ended by signal 2 \(SIGINT\);^\^C;^forever was stopped
EXPECT_PIPE  = ^1 line, 3 words, 14 bytes;^301 lines, 1212 words;^given: arguments .xpipe.;^p . q\s*$$;^1 line, 2 words, 10 bytes;^unknown command: nosuch2;^only the last command of a pipeline
EXPECT_JOBS  = ^\[1\] cat bin/ls bin/ls . cat > big4;^\[2\] forever sleep > flog;^\[3\] forever yield;^forever: yield until stopped;^\[2\]- running  forever sleep > flog;^\[3\]\+ running  forever yield;^\[3\] killed  forever yield;^\[2\] killed  forever sleep > flog;^kill: no job 9;^\[1\] done  cat bin/ls bin/ls . cat > big4;^\[[0-9]+\] forever sleep\s*$$;^\[[0-9]+\]\+ running  forever sleep\s*$$;\[shell\] fg: job [0-9]+ in the foreground;\[shell\] ctrl\+z: SIGTSTP to 1 program;\[shell\] job [0-9]+ stopped by SIGTSTP;^\[[0-9]+\]\+ stopped  forever sleep\s*$$;\[shell\] bg: job [0-9]+ continued \(SIGCONT\);^\[[0-9]+\]\+ forever sleep &;\[shell\] fg: job [0-9]+ over, no job in the foreground;^fg: no current job;^bg: no current job;^kill: no such job;^no jobs;^ps is one of the shell.s own commands: it cannot run in the background;\[[0-9]+\] write bgfile bgmade;^bgmade\s*$$;^\[[0-9]+\]\+ stopped  cat > ttinf\s*$$;\[shell\] job [0-9]+: asks for the keyboard in the background - stopped \(SIGTTIN, K45\);^\[[0-9]+\]\+ stopped \(wants input\)  cat > ttinf\s*$$;^x & y\s*$$;$(EXPECT_LANGUAGE);$(EXPECT_EDIT)
# EXPECT_NAMES: the names the shell may ask for, in shell.service's order
# (mnt.release, after install.disk.3: installer-gui-1, the shell's `install`
# asks mnt to let go of its target.)
# (gpu3d, after files.slots: k229-virgl-1's, added here by k229-blend-1).
# (drivers drivers.admin, after jit: ddk-1's, added here by ddk-2.)
# (wireguard, after wlan: wireguard-1's `wg`.)
# (mdns mdns.publish, after imaged: mdns-1's `dns-sd` and `print`.)
# software.admin, after mdns.publish: appstore-1's (the Software window's service).
# (smb smb.look smb.admin, after them: smb-1's `smb`.)
EXPECT_NAMES = \[registry\] ready;\[registry\] fs may ask for: disk power.watch\s*$$;\[registry\] shell may ask for: keys display init system system.debug files files.look tmp tmp.look mnt mnt.look dev proc disk.look;^keys display init system system.debug files files.look tmp tmp.look mnt mnt.look dev proc disk.look nic nic.wlan net net.admin windows trace trace.symbols install.disk install.disk.2 install.disk.3 mnt.release boot.disk audio init.services init.power settings settings.change settings.admin audit swap keyring keyring.admin keyring.volumes keyring.host keyring.kernels packages screen.mode tpm.check bluetooth bluetooth.admin bluetooth.audio wlan wireguard power.watch imaged mdns mdns.publish software.admin smb smb.look smb.admin jit drivers drivers.admin carried.build-code files.unlock files.slots gpu3d windows.sessions efi efi.look\s*$$;^files: there for the shell;^disk: no such service - for the shell;\[registry\] shell asked for .disk.: it is not in its namespace;^nosuch: no such service - for the shell;\[registry\] asked to crash;\[init\] registry ended with code 1 - restarting it;^files.look: there for the shell
# The services init supervises (K144): listed, dev stopped and started
# again, and the registry and a name that is no service refused.
EXPECT_SERVICE = ^registry running;^fs running, watched;\[init\] stopped dev, when asked;(^|> )dev stopped(\s*$$|\[);\[init\] started dev, when asked;(^|> )dev started(\s*$$|\[);^service: registry cannot be stopped: the system runs on it;^service: no service is called nosuch
# A request that crashes the file service (K148): it dies twice, and the
# third time the request is refused and the service stays up.
EXPECT_POISON = ^poisoned: 1: the file service died serving it;^poisoned: 2: the file service died serving it;\[fs\] the last one died serving a request \([0-9a-f]+\): 2 times now: refused from now on;\[fs\] a request it died serving 2 times: refused;^poisoned: 3: refused;^poisoned: the file service is there
# Switching off only on "init.power" (K28): a program with "init" is
# refused.
EXPECT_ASKOFF = ^askoff: init said: error: switching off is not asked on this channel
# init started again (K147): it ends when asked, keeper starts the next,
# which adopts every service still running; and answers again.
EXPECT_KEEPER = ^init is starting again;\[init\] asked to start again: ending;\[keeper\] init ended \(code 0\) - starting it again;\[init\] started again: taking back what the last one kept;\[init\] adopted, still running: registry .*shell;^shell running
# An open file and a watch outlive the file service (K146): it dies, is
# started again, takes them back from its hold, and serves them.
# boot64-test's only (etc/fs-hold-removes on its disk, fs-meta-1): survive's
# removal, held, made again from the intent log after the file service's
# crash.
EXPECT_HELD_REMOVE = \[fs\] a removal held however little is free \(etc/fs-hold-removes is there\);\[fs\] made again from the last one's intent log: [1-9][0-9]* changes it answered, [1-9][0-9]* of them removals
EXPECT_SURVIVE = ^survive: the file service died, and was started again;\[fs\] made again from the last one's intent log: [1-9][0-9]* changes it answered, [0-9]* of them removals;\[fs\] taken back from the last one: [1-9][0-9]* open files and directories, [1-9][0-9]* watches;^survive: a file written just before it was as answered, and one removed was gone: kept;^survive: the open file was read through the same handle: kept;^survive: 100 open files renamed at once were kept as they became: kept;^survive: the open files moved before it were kept as they became: kept;^survive: the watch heard of survive/new
# The machine's settings (K150), set, read and listed; and the audit log
# (K113): init's stopping dev when asked, and the names setting was given.
EXPECT_SETTINGS = \[settings\] ready;^setting: time.zone=utc;\[settings\] time.zone=utc;^utc\s*$$;^time.zone=utc;\[audit\] ready;^[0-9]+ [0-9]+ init: stopped dev, when asked;^[0-9]+ [0-9]+ registry: shell gave setting: settings=settings.change settings.admin swap\s*$$
# The kernel's log behind a right (K111): the shell's programs have it,
# and a program started without it is refused.
EXPECT_LOGRIGHT = ^logcheck: may write the kernel log: yes;^logcheck: the child may write the kernel log: no; its write refused: yes
# The SSH session's terminal without SSH (K185, pty-2): ptytest is the
# client of a taaj::pty::Session with a real shell on its other end -
# typing, echo, CRLF, stty size before and after a resize, Ctrl+C, exit.
EXPECT_PTY   = ^ptytest: [0-9]+ checks, all passed
# The names a program is given (J62): ls and write by their manifests;
# given with files and with readonly - /system's packages too, for a
# compiler there (libc-dev-1, users-system-1) - and "swap" with them
# (swap-default-1: its heap in swap), the whole list, to the end.
# smb and smb.look too, for the programs that use files (smb-1).
EXPECT_GIVE  = \[registry\] shell gave ls: files=files.look tmp=tmp.look mnt=mnt.look smb=smb.look efi=efi.look dev proc packages swap\s*$$;\[registry\] shell gave write: files tmp mnt smb dev proc swap\s*$$;\[registry\] shell gave given: files tmp dev proc packages swap\s*$$;\[registry\] shell gave given: files=files.look tmp=tmp.look dev proc packages swap\s*$$;^given: it may ask for: files tmp dev proc packages swap\s*$$
# The keyboard as a program's standard input: lines typed to wc and to
# cat (into a file) and ended with Ctrl+D; and a program stopped with
# Ctrl+C while it waits for a line - what was typed to it is nobody's,
# and the next line is the shell's, whole. (Typed after C_KEYS' waits:
# while clib still ran, on a busy host, these lines were typed to it and
# the Ctrl+C stopped it - intremap64-test, serial-share-1.)
KEYBOARD_KEYS = w c ret t w o spc w o r d s ret ctrl-d c a t spc shift-dot spc t y p e d ret k e p t spc l i n e ret ctrl-d c a t ret a b c ctrl-c e c h o spc c l e a n ret
EXPECT_KEYBOARD = ^1 line, 2 words, 10 bytes;^\[shell\] line: .echo clean.;^cat was stopped
# sh-1's language at the keyboard (shell-6): `command -v` finds a program
# where the keyboard's shell would run it; `set -o pipefail` gives a
# pipeline's last failing status, and without it the last command's;
# `trap` keeps an EXIT trap, and a trap on INT runs after Ctrl+C at the
# prompt. Tab after `service st` lists its subcommands, and after `$`
# a variable's name is completed (K267). Since shell-7 traps on the
# kernel's signals too: TERM and HUP sent to the shell itself (`kill -TERM
# $$`), CHLD when a background program ends. (The EXIT trap running is
# gui-test's: a second terminal's shell ends. The first terminal's never
# does.) shell-9: `wc -` and Tab twice lists its options with what they
# do. shell-10: with HIGHLIGHT=1, a quoted argument is sent in yellow
# from its opening quote (SGR 33) when its closing quote is typed; then
# HIGHLIGHT is unset, so nothing after it is coloured. shell-12: before
# that, `echo a | | x` is typed (and dropped with Ctrl+U): the second
# `|` is shown on red (SGR 41), where sh-1's parser refuses the line;
# shell-14: and sh-1's reason greyed after it (Ctrl+U drops the line, so
# the reason in the log can only be the hint's).
# shell-13: a file put in /bin while the colours are on wakes the prompt
# (its watch): the commands known are listed again. shell-15: and one
# put in the root (where LLVM's tools go). After HIGHLIGHT is unset (the
# watches closed), the second `ps` must count the same channels as the
# first: the file service drops a closed watch at once (watch-sweep-1),
# with no change needed to find it closed. hlnew and hlroot are removed
# each time: /bin and the root are left as they were found.
SH1_KEYS = c o m m a n d spc minus v spc l s ret \
           s e t spc minus o spc p i p e f a i l semicolon spc f a l s e spc shift-backslash spc t r u e semicolon spc e c h o spc p i p e f a i l equal shift-4 shift-slash ret \
           s e t spc shift-equal o spc p i p e f a i l semicolon spc f a l s e spc shift-backslash spc t r u e semicolon spc e c h o spc p l a i n equal shift-4 shift-slash ret \
           t r a p spc apostrophe e c h o spc b y e apostrophe spc shift-e shift-x shift-i shift-t ret t r a p ret \
           t r a p spc apostrophe e c h o spc g o t spc i n t apostrophe spc shift-i shift-n shift-t ret ctrl-c t r u e ret t r a p spc minus spc shift-i shift-n shift-t ret \
           s e r v i c e spc s t tab tab ctrl-u \
           w c spc minus tab tab ctrl-u \
           t a b v a r equal 7 ret e c h o spc shift-4 t a b v tab ret \
           t r a p spc apostrophe e c h o spc g o t spc t e r m apostrophe spc shift-t shift-e shift-r shift-m semicolon spc k i l l spc minus shift-t shift-e shift-r shift-m spc shift-4 shift-4 semicolon spc t r u e ret \
           t r a p spc apostrophe e c h o spc g o t spc h u p apostrophe spc shift-h shift-u shift-p semicolon spc k i l l spc minus s spc shift-h shift-u shift-p spc shift-4 shift-4 semicolon spc t r u e ret \
           t r a p spc apostrophe e c h o spc g o t spc c h l d apostrophe spc shift-c shift-h shift-l shift-d semicolon spc w c spc w e l c o m e spc shift-7 ret \
           w a i t semicolon spc t r u e semicolon spc t r a p spc minus spc shift-t shift-e shift-r shift-m spc shift-h shift-u shift-p spc shift-c shift-h shift-l shift-d ret \
           shift-h shift-i shift-g shift-h shift-l shift-i shift-g shift-h shift-t equal 1 ret e c h o spc apostrophe q spc q apostrophe spc h l ret e c h o spc a spc shift-backslash spc shift-backslash spc x ctrl-u w r i t e spc b i n slash h l n e w spc x ret see:[shell],/bin,changed r m spc b i n slash h l n e w ret w r i t e spc h l r o o t spc x ret see:[shell],the,root,changed r m spc h l r o o t ret u n s e t spc shift-h shift-i shift-g shift-h shift-l shift-i shift-g shift-h shift-t ret
# What an option does is drawn beside it on the screen only: the log has
# how many names had one ("3 with what they do"), so that is looked for.
EXPECT_SH1 = ^/(bin/)?ls\s*$$;^pipefail=1\s*$$;^plain=0\s*$$;^trap -- 'echo bye' EXIT;^got int\s*$$;\[shell\] Tab listed 3 names: start status stop\s*$$;\[shell\] Tab listed 3 names, 3 with what they do: -c -l -w\s*$$;\[shell\] line: .echo [$$]tabvar .;^7\s*$$;^got term\s*$$;^got hup\s*$$;got chld\s*$$;\[shell\] /bin changed \([0-9]+ events\): [0-9]+ commands known;\[shell\] the root changed \([0-9]+ events\): [0-9]+ commands known
# What the prompt draws as a line is typed (shell-10's yellow, shell-12's
# red, shell-14's reason) goes to the screen only (`screen_only`): a PC's
# serial log never has it. On aarch64-keys-test's serial terminal the log
# is the screen, so it is looked for there alone.
EXPECT_SH1_DRAWN =
SH1_DRAWN = 33m'q q';41m\|;syntax error: '\|' where a command should be
EXPECT_ERR   = ^cat: nofile: no such file or directory;^0 lines, 0 words, 0 bytes;^ls: nodir: no such file or directory
# Keys typed while the display lags (K?-lost-key): it reads nothing for
# 3 s but answers init, and a line of 36 keys is typed meanwhile - 72
# key messages for a queue of 32. The keyboard's driver holds the rest
# and sends them once there is room: the whole line runs. (It used to
# drop them - the likeliest way the Enter that ran two commands together
# under make test64's load was lost, K?-lost-key.) On AArch64's serial
# terminal the keys go straight to the shell, and the same line runs.
HELD_KEYS    = d i s p l a y spc d e a f spc 3 ret ~ e c h o spc a b c d e f g h i j k l m n o p q r s t u v w x y z a b c d ret ~
EXPECT_HELD  = ^abcdefghijklmnopqrstuvwxyzabcd\s*$$
TEST_EXPECT  = $(EXPECT_HELD);$(EXPECT_SHELL);$(EXPECT_FILES);$(EXPECT_DISK);$(EXPECT_RUN);$(EXPECT_DIRS);$(EXPECT_CD);$(EXPECT_MOVE);$(EXPECT_QUOTE);$(EXPECT_REDIR);$(EXPECT_PIPE);$(EXPECT_JOBS);$(EXPECT_NAMES);$(EXPECT_SERVICE);$(EXPECT_POISON);$(EXPECT_SURVIVE);$(EXPECT_SETTINGS);$(EXPECT_LOGRIGHT);$(EXPECT_PTY);$(EXPECT_ASKOFF);$(EXPECT_KEEPER);$(EXPECT_GIVE);$(EXPECT_ERR);$(EXPECT_KEYBOARD);$(EXPECT_SH1);$(EXPECT_SH1_DRAWN)$(EXPECT_C)
# The disk the boot tests attach: a 4 MiB TaajFS volume made on the host
# by tfstool, with one file in it for the OS to read. After the boot,
# check-boot.sh reads back - with tfstool again - the file the OS wrote.
# Also on it: the programs that exist nowhere else - the kernel image
# does not contain them: ls, cat, write, append, rm, mkdir, mv and cp, which the shell
# runs as commands, and primes - and the first 300 bytes of primes, as a file that looks
# like a program and is not. And `long`, 300 lines: more than a screen,
# printed faster than the display draws. And two directories made on the
# host: docs, with a file in it, and tools, with a program in it - run by
# its path. The test then moves about in them with cd: writes a file by
# a bare name in docs, reads it from docs/deep as ../here, runs ./given
# in tools, stands in a directory while it is removed, and climbs back
# to the root - twice, by ".." and by a bare `cd` - to write there.
# And it moves things: a file to a new name, into a directory, out again
# by a relative path; a directory with a file in it, there and back; and
# copies a short file and one several messages long.
# And it quotes: text with two spaces kept by double quotes (and not
# kept without), a directory and a file with spaces in their names, by
# all three ways of writing one, an empty argument, and two lines that
# must not run - a quote never closed, a backslash with nothing after.
# And it joins commands with |: two programs, and three with 50 KB
# between them, which must arrive exact; an input file at the start and
# an output file at the end; one of the shell's own commands first; a
# writer that never stops, ended by its reader leaving; and the lines
# that must not run.
# And it runs lines that end in & in the background: a pipeline that
# writes 50 KB to a file while the next lines are typed, which must
# arrive exact; two programs that never end, listed by jobs and ended by
# kill; one of the shell's own commands before a program; wait; and the
# lines that must not run.
# And services are found by name: the shell lists the names that exist
# for it, asks for one that does and for one that exists only for fs;
# then the registry is made to crash, and after init has started
# another and told it everything again, a name is still found and a
# file still read.
# And it runs a program written in C: its arguments as argc and argv,
# what it returns from main and what it passes to exit as its exit
# code, and its output - through write - on the screen, into a file,
# and down a pipe.
# And complaints go to standard error: on the screen though the output
# went to a file (which must hold none of it) or down a pipe (where
# the next program must count nothing).
# And it redirects: the shell's own output and a program's into files,
# replacing and adding; a file as a program's input; both at once, for a
# text and for a file of 50 messages - more than a channel holds, so
# both ends have to wait for each other - which must arrive exact;
# and what must not run, or must not write.
USER_BIN     = user/target/$(USER_TARGET)/release
TFSTOOL_RS   = tools/tfstool-rs/target/release/tfstool
# TheTaaJ's own ISO writer (J24), for every image (and the scripts that
# make their own): an absolute path, as the scripts run elsewhere.
export MKISO = $(CURDIR)/tools/mkiso/target/release/mkiso
# Packages (J98, J100): the tool, the key this tree signs its packages
# with (build/signing.seed and .pub, made by the first build here,
# docs/signatures.md), and the version every package of the build has.
# SIGNING_KEY names another key (NAME.seed and NAME.pub), as KERNEL_KEY
# does the kernel's: a build that is to give the same disks as another
# (repro-2) is given that one's key, since a key made here is new bytes.
PKGTOOL         = tools/pkgtool/target/release/pkgtool
SIGNING_KEY    ?= $(BUILD_DIR)/signing
# The release key (K106, pkg::release, docs/signatures.md's "The release
# key"): a release build is given, from outside the tree, a release
# line's intermediate key and the root's public key - never the root's
# private key, which signs on its own machine and nowhere else:
#   TAAJ_RELEASE_KEY=/path/NAME   NAME.seed, NAME.pub, and NAME.cert (the
#                                 root's certificate for it, pkgtool certify)
#   TAAJ_RELEASE_ROOT=/path/R.pub the root's public key
# as variables of make or of the environment. Then everything this tree
# signs is signed with NAME (it takes SIGNING_KEY's place), and a disk
# trusts the root (packages/roots/release.pub) and the certificate
# (packages/trusted/release.cert) - never build.pub. Without them, the
# default: the tree's own key, made here, and build.pub on every disk.
# Nothing of the release key is ever written into the tree or a log.
TAAJ_RELEASE_KEY  ?=
TAAJ_RELEASE_ROOT ?=
ifneq ($(TAAJ_RELEASE_KEY)$(TAAJ_RELEASE_ROOT),)
ifeq ($(TAAJ_RELEASE_KEY),)
$(error TAAJ_RELEASE_ROOT is given without TAAJ_RELEASE_KEY, the intermediate key it certified)
endif
ifeq ($(TAAJ_RELEASE_ROOT),)
$(error TAAJ_RELEASE_KEY is given without TAAJ_RELEASE_ROOT, the root's public key)
endif
$(foreach file,$(TAAJ_RELEASE_KEY).seed $(TAAJ_RELEASE_KEY).pub $(TAAJ_RELEASE_KEY).cert $(TAAJ_RELEASE_ROOT),$(if $(wildcard $(file)),,$(error the release key: there is no $(file))))
SIGNING_KEY := $(TAAJ_RELEASE_KEY)
endif
# The tree's key and pkgtool, for the disks test scripts make themselves
# (kernel64/scripts/sign-disk.sh, K106, k133-k106-1): their /bin signed as
# a real disk's is. tfstool-rs, which every such test needs, makes both.
export TAAJ_SIGN_KEY := $(abspath $(SIGNING_KEY))
export TAAJ_PKGTOOL := $(abspath $(PKGTOOL))
PACKAGE_VERSION = 0.1.0
# What `sysinfo` and the settings window's About page say they were
# built from (K227): the commits of TheTaaJ and TheKernel, and the day.
# Read with option_env! in those two programs only (taaj::build!), so a
# new commit relinks them and nothing else; "unknown" outside git.
# The day is TheTaaJ's commit's (UTC), not the day of the build: the same
# source makes the same image whenever it is built (reproducible builds,
# sysinfo-1b) - and a build day would relink both programs every midnight.
# Outside git: SOURCE_DATE_EPOCH's day if one is given, else "unknown" -
# never the day of the build (repro-1: a tree copied without .git, as a
# build on TheTaaJ may be, must give the same bytes on any day).
#
# The same rule for every other date a build writes (repro-1, J25: the
# same commit gives the same image, from any directory, at any time):
# SOURCE_DATE_EPOCH, the reproducible-builds convention, is TheTaaJ's
# commit's time. mkiso takes it for the ISO's dates and its disk
# signature (from the image's bytes, not random); mkfs.fat for the ESP's
# volume id and dates, mtools for its files' dates (run with TZ=UTC0:
# mtools writes local time, so a builder east or west of Greenwich made
# other bytes - selfbuild-6; mkfs.fat writes UTC); the bootloader's
# revision tool for revision.h (no count-up then); clang for __DATE__.
# Given from outside, it is kept; outside git, there is none.
ifeq ($(origin SOURCE_DATE_EPOCH),undefined)
SOURCE_DATE_EPOCH := $(shell git log -1 --format=%ct 2>/dev/null)
endif
ifneq ($(SOURCE_DATE_EPOCH),)
export SOURCE_DATE_EPOCH
endif
# The disks (TaajFS) the same bytes too (repro-2): REPRO_DISKS=yes asks
# tfstool and pkgtool for their reproducible mode (TAAJ_REPRODUCIBLE=1,
# tools/tfstool-rs/src/repro.rs) - every time they write
# SOURCE_DATE_EPOCH's, a new volume's id made from the disk's file name,
# a GPT disk's GUIDs from its contents, ML-DSA's deterministic signing -
# and SIGNING_KEY gives the key. Not the default, unlike the image's
# dates: a kept run disk would get a source put from a changed tree
# stamped older than the objects built from the last one (make on TheTaaJ
# would not build it again), and two disks made apart would share a
# volume id, which TheTaaJ tells disks apart by (volid-1).
REPRO_DISKS ?= no
ifeq ($(REPRO_DISKS),yes)
ifeq ($(SOURCE_DATE_EPOCH),)
$(error REPRO_DISKS=yes needs SOURCE_DATE_EPOCH: the commit's time (git), or given)
endif
export TAAJ_REPRODUCIBLE := 1
endif
export TAAJ_COMMIT := $(or $(shell git rev-parse --short HEAD 2>/dev/null),unknown)
export TAAJ_KERNEL_COMMIT := $(or $(shell git -C kernel rev-parse --short HEAD 2>/dev/null),unknown)
export TAAJ_BUILD_DATE := $(or $(shell TZ=UTC0 git log -1 --format=%cd --date=format-local:%Y-%m-%d 2>/dev/null),$(if $(SOURCE_DATE_EPOCH),$(shell date -u -d @$(SOURCE_DATE_EPOCH) +%Y-%m-%d 2>/dev/null)),unknown)
DISK_PROGRAMS = ls cat write append rm mkdir mv ln cp wc yes primes forever given niccheck net6check ping netinfo route netbench netstress netfilter timesync service poisoned askoff survive namesurvive memuser netsurvive mail netescape tlsget setting audit logcheck udpecho udpsend udpdrain tcpecho tcpsend httpd counter edit killcheck log top trace profile debug jobcheck
# The web site httpd gives out (user/www), put in the directory www of a
# disk: put-site DISK. Only the run disks and the HTTP test's disk have
# it - the other test disks are counted, directory by directory.
SITE_DIR     = user/www
SITE_FILES   = index.html style.css about/index.html look/index.html look/look.css look/tile.png look/photo.jpg
define put-site
	@$(TFSTOOL_RS) mkdir $(1) www > /dev/null 2>&1; $(TFSTOOL_RS) mkdir $(1) www/about > /dev/null 2>&1; $(TFSTOOL_RS) mkdir $(1) www/look > /dev/null 2>&1; true
	@for file in $(SITE_FILES); do \
	    $(TFSTOOL_RS) rm $(1) www/$$file > /dev/null 2>&1; \
	    $(TFSTOOL_RS) put $(1) www/$$file $(SITE_DIR)/$$file > /dev/null || exit 1; \
	done
endef
# What Tab offers after the ported programs (shell-9, K267): their
# descriptions (user/complete), put in /etc/complete of a run disk - the
# disks with TCC and LLVM. put-complete DISK.
COMPLETE_FILES = tcc clang ld.lld llc llvm-mc
define put-complete
	@$(TFSTOOL_RS) mkdir $(1) etc > /dev/null 2>&1; $(TFSTOOL_RS) mkdir $(1) etc/complete > /dev/null 2>&1; true
	@for file in $(COMPLETE_FILES); do \
	    $(TFSTOOL_RS) rm $(1) etc/complete/$$file > /dev/null 2>&1; \
	    $(TFSTOOL_RS) put $(1) etc/complete/$$file user/complete/$$file > /dev/null || exit 1; \
	done
endef
# The desktop's programs (K126: notify), on a line of their own: the
# list above is shared with the libc lane's tools (J47, J48).
DISK_PROGRAMS += notify calc settings view fileman
# The desktop's kept picture (desktop-basics-1): read, decoded and given
# to the display by `wallpaper`, which the first shell starts at boot.
DISK_PROGRAMS += wallpaper
# The sound card's test tone (K47), and WAV files played (K48).
DISK_PROGRAMS += beep play record
# The sound's delay (K239, k239-lead-1): the driver's lead and underruns.
DISK_PROGRAMS += soundlag
# The power events (K159): the lid, the source, the batteries, suspend.
DISK_PROGRAMS += powerwatch
# The packaged drivers' harness's client (ddk-1): `taaj-sdk driver test`
# types it; `drivers` starts it as the escape probe.
DISK_PROGRAMS += ddkcheck
# The CPU's temperature (K243), on a line of its own.
DISK_PROGRAMS += temp energy
# The CPUs' power policy from the shell (K157, k157-cpu-power-1): it says
# the policy's levers are the cpupower service's alone (the same program).
DISK_PROGRAMS += cpupower
# Hibernation's first step (K245): an image of memory, on test disks.
DISK_PROGRAMS += hibernate
# The volume (K237), on a line of its own.
DISK_PROGRAMS += volume
# The sound cards, and the one the sound goes to (K240, k240-switch-1).
DISK_PROGRAMS += sound
# The SSH session's terminal, tested without SSH (K185, pty-2).
DISK_PROGRAMS += ptytest
# The voice (K127): text spoken, by the screen reader's synthesizer.
DISK_PROGRAMS += say
# The installer (K12), on a line of its own too, and the kernels' A and
# B (K132).
DISK_PROGRAMS += install kernels
# The discard test (J117): the installer's disks, each driver's TRIM.
DISK_PROGRAMS += discardcheck
# The screen's mode, where a driver can set it (K217).
DISK_PROGRAMS += mode
# The TPM through tpmd's "tpm.check" (tpmd-1, K182; MaK-WSL's 305).
DISK_PROGRAMS += tpmcheck
# The pager and swap tests (K88, K89, E5).
DISK_PROGRAMS += pagecheck swapcheck
# Programs paged in from their files (J29 part 2): the test, and the big
# program it starts - on paged64-test's and aarch64-paged-test's disks
# alone (PAGED_PROGRAMS, given as their APPS), not in DISK_PROGRAMS:
# pagedprog is 6 MiB of constants, and in DISK_PROGRAMS it went on every
# test disk. The 32 MiB ones (BOOT_TEST_DISK_BLOCKS) were left with 388
# blocks free in the stack of 2026-12-25 (2300 on main), and boot64-
# test's clib could not write its 1 MiB file to map (stack-mak-1's log).
PAGED_PROGRAMS = pagedcheck pagedprog
# g6's name for the same list (stack-g6-1 kept pagedprog off the other
# disks its own way; stack-night-1 keeps one list).
PAGED_DISK_PROGRAMS = $(PAGED_PROGRAMS)
# Paged programs through a restart of the file service (k88-restart-1).
DISK_PROGRAMS += pagerrestart
# A heap made of swap (K208).
DISK_PROGRAMS += heapswap
# The keyring (K182): the program, and its boot test's.
DISK_PROGRAMS += keyring keycheck keyescape settingsescape holdcheck mkvol
# The window step of the escape fuzzer (K248, displayescape-1).
DISK_PROGRAMS += displayescape
# The GPU's 3D contexts checked from a program (K229, k229-virgl-1).
DISK_PROGRAMS += virglcheck
# K248's race step (raceescape-1): a wait's list and a dying thread's robust list rewritten while the kernel reads them.
DISK_PROGRAMS += raceescape
# K106: signed programs, checked from a program.
DISK_PROGRAMS += signcheck
# devsign (K106's rest, k106-dev-1): signs the programs a user built,
# ~/bin/signed, through the session's own key ring.
DISK_PROGRAMS += devsign
# Attributes (J111): a file's named, typed values.
DISK_PROGRAMS += attr
# What the system is and runs on (K227): its release, build, CPU,
# machine, firmware, memory and uptime.
DISK_PROGRAMS += sysinfo
# The PCI devices and the programs driving them (K227).
DISK_PROGRAMS += lsdev
# The applications (K236): on the run disks, and on the test disks of
# the tests that use them (make-test-disk's third argument), not on
# every 12 MiB test disk - each draws text, so each carries the shaper
# and Unicode's tables (~0.5 MB): with the media player on all of them
# they had 148 blocks free, below TEST_DISK_MIN_FREE (desktop-5's
# journal entry, bug 1). One line each.
# The media player (K236's first application): a WAV file in a window.
APP_PROGRAMS += player
# The input method (K234): pinyin composed in a window of its own, and
# typed into the window with the focus.
APP_PROGRAMS += ime
# The software rasteriser's demo (K230): a turning cube, drawn on the CPU.
APP_PROGRAMS += gldemo
# Files and settings found by name, in a window (K233): what the panel
# menu's search must not look for itself - the display never waits on the disk.
APP_PROGRAMS += search
# Programs found, installed, updated and removed, in a window (K236,
# appstore-1): it asks softwared, built into the kernel, for each change.
APP_PROGRAMS += software
# A reader of local web pages (K235's first step): HTML laid out in a window.
APP_PROGRAMS += browse
# PDF files in a window (pdf-1, K298): pdfview shows them, pdfrender -
# started by it with nothing - reads and draws them.
APP_PROGRAMS += pdfview
APP_PROGRAMS += pdfrender
# The time, a stopwatch and a timer (K236), on the toolkit.
APP_PROGRAMS += clock
# A month at a time (K236), on the toolkit.
APP_PROGRAMS += calendar
# The address book (contacts-1, K309): vCards in ~/Contacts; contacts64-test drives it.
APP_PROGRAMS += contacts
# The app guide's example (K275, toolkit-1): edit-test starts it.
APP_PROGRAMS += greet
# The toolkit's elements in one window (widgets-1): gui-test drives it.
APP_PROGRAMS += widgets
# The services and .local names on the link (mdns-1), and driverless
# printing (IPP Everywhere): on the run disks and mdns64-test's, not on
# every test disk (print carries TLS, HTTP and the picture decoders).
APP_PROGRAMS += dns-sd print
# A window drawn at its monitor's scale, that takes dropped files
# (desktop-k232-1): monitors64-test drives it; the app guide's example.
APP_PROGRAMS += sharp
# The installer in a window (K12, installer-gui-1): installer-gui64-test
# drives it; on the run disks beside `install`.
APP_PROGRAMS += installer
# The host's gdb debugging a program (K262, debug-server-1).
DISK_PROGRAMS += debugserver
# Indexes and queries (J112): files found by their attributes.
DISK_PROGRAMS += query index
# The scrub (J116): a volume's metadata read with its copies, mended.
DISK_PROGRAMS += scrub
# Encrypted volumes (K184): the boot test's program.
DISK_PROGRAMS += tfscrypt
DISK_PROGRAMS += snapcheck snap
# Backups and restores (K303, backup-1): backup64-test drives it.
DISK_PROGRAMS += backup
# TRIM, quotas and growth on TheTaaJ (fstools-1): fstrim, quota, growfs.
DISK_PROGRAMS += fstrim quota growfs
# Films in a window (K236, video-1): Motion JPEG AVI with PCM sound,
# read a chunk at a time. Its test film is made by tools/make-test-avi.py.
APP_PROGRAMS += video
# A drawing program (K236, paint-1): PNG files, saved with image::png::encode.
APP_PROGRAMS += paint
# The applications made by tools/new-app.py (app-template-1; docs/app-guide.md,
# "The template"): a Rust one is `APP_PROGRAMS += NAME` (user/src/bin/NAME.rs),
# a C one on libtaajui `C_APP_PROGRAMS += NAME` (taajui/c/NAME.c, built by
# taajui64 and taajui-aarch64 as notes is, and put on the run disks beside
# the other programs). Each is booted by `make app64-test APP=NAME`, which
# runs its own tools/app-tests/NAME-test.sh. The tool adds its lines just
# above the marker line under this one - keep the marker.
C_APP_PROGRAMS =
# new-app: the applications' lines go above this one
# The video player's test film (video-1): made here, never downloaded -
# 3 s of 160x120 Motion JPEG at 10 frames a second with a 440 Hz tone.
TEST_CLIP = $(BUILD_DIR)/test-clip.avi
$(TEST_CLIP): tools/make-test-avi.py
	@mkdir -p $(dir $@)
	python3 -I tools/make-test-avi.py $@
.PHONY: test-clip
test-clip: $(TEST_CLIP)
# The run disks' samples (desktop-basics-1): pictures, music and a film in
# /Samples, made here by tools/make-samples.py (about 1.7 MB, never
# downloaded) and put by tools/put-samples.sh - what view, player, video
# and the wallpaper have to show on a machine just installed.
SAMPLES_DIR = $(BUILD_DIR)/samples
SAMPLES_MADE = $(SAMPLES_DIR)/.made
$(SAMPLES_MADE): tools/make-samples.py tools/make-test-avi.py
	@mkdir -p $(SAMPLES_DIR)
	@python3 -I -B tools/make-samples.py $(SAMPLES_DIR) | tail -1
	@touch $@
.PHONY: samples
samples: $(SAMPLES_MADE)
# Bluetooth (K219, bt-4): the radios, a search, what was found.
DISK_PROGRAMS += bt
# Wi-Fi (K218, k218-sim-1): scan, join, leave, status - asked of wlan.
DISK_PROGRAMS += wifi
# WireGuard (wireguard-1): tunnels imported, up, down, shown - asked of
# the wireguard service.
DISK_PROGRAMS += wg
# SMB shares (smb-1, K302): mount, unmount, list - asked of smbfs.
DISK_PROGRAMS += smb
# The CPUs, online and off (K256): listed by anyone; taken offline or
# brought back only with the power right.
DISK_PROGRAMS += cpus
# Smaller, online (shrink-1).
DISK_PROGRAMS += shrinkfs
# put-program DISK NAME FILE (J55): a program into /bin on a disk that is
# kept from one run to the next - /bin made if it is not there yet, and
# the copy an older disk had in the root taken away, or it would be found
# first (libc and the shell look in / and then /bin).
define put-program
$(TFSTOOL_RS) mkdir $(1) bin > /dev/null 2>&1; $(TFSTOOL_RS) rm $(1) $(2) > /dev/null 2>&1; $(TFSTOOL_RS) rm $(1) bin/$(2) > /dev/null 2>&1; $(TFSTOOL_RS) put $(1) bin/$(2) $(3) > /dev/null
endef
# Signed programs on the run disks (K106, k106-3): since k106-2 the
# shell grants a program its manifest's names only if /bin/signed lists
# it, signed by a key in packages/trusted. The test disks have both
# (make-test-disk-from); the run disks (make run64, run-aarch64, the
# stick, and so what `install` copies) get them here. put-signed-program
# DISK NAME FILE writes the program's file into DISK.tosign; sign-run-disk
# signs what that list names - each name's last file - with this tree's
# key, and puts the list and the key on the disk. Only what make put
# there is signed: a program made on TheTaaJ itself and left in /bin of
# a kept run disk is not, so it still runs with no names.
#
# The run disks made of packages (J100), as the test disks are since
# crypto-1: put-signed-program also writes "NAME FILE" into DISK.topack,
# and install-run-packages DISK, before sign-run-disk, makes each a
# package of its own (bin/NAME, its manifest from user/manifests, signed
# with this tree's key) and installs them all, each recorded in
# var/packages. A kept disk's programs from before, put by make and so
# no package's, are taken over by their packages (pkgtool install
# --adopt); a file of another package's never is, and a file no package
# names - a program the user made in /bin - is left alone.
define put-signed-program
echo "$(2) $(3)" >> $(1).topack && echo "$(3)" >> $(1).tosign
endef
# install-run-packages DISK: what DISK.topack names, each name's last
# file, as packages, installed in name order (byte order: repro-2). A
# name's copy in the root, from a disk older than /bin (J55), goes, as
# put-program took it away.
define install-run-packages
	@rm -rf $(1).packages && mkdir -p $(1).packages
	@tac $(1).topack | awk '!seen[$$1]++' | LC_ALL=C sort > $(1).topack.last
	@while read name file; do \
	    [ -f "$$file" ] || { echo "FAIL: no $$file to put on $(1) (build it first)" >&2; exit 1; }; \
	    [ "$$(basename "$$file")" = "$$name" ] || { echo "FAIL: $$file put on $(1) as $$name: a program's package takes its file's name" >&2; exit 1; }; \
	    $(TFSTOOL_RS) rm $(1) $$name > /dev/null 2>&1; \
	    $(PKGTOOL) programs $(1).packages --key $(SIGNING_KEY).seed --version $(PACKAGE_VERSION) --bin "$$(dirname "$$file")" --manifests user/manifests $$name || exit 1; \
	done < $(1).topack.last
	@$(PKGTOOL) install $(1) --trust $(SIGNING_KEY).pub --adopt $$(awk '{ print "$(1).packages/" $$1 ".pkg" }' $(1).topack.last)
	@rm -rf $(1).packages $(1).topack $(1).topack.last
endef
define sign-run-disk
	@$(TFSTOOL_RS) mkdir $(1) packages > /dev/null 2>&1; $(TFSTOOL_RS) mkdir $(1) packages/trusted > /dev/null 2>&1; true
	$(call put-trust,$(1))
	@$(PKGTOOL) sign-bin $(1).signed --key $(SIGNING_KEY).seed $$(tac $(1).tosign | awk -F/ '!seen[$$NF]++') > /dev/null
	@$(TFSTOOL_RS) rm $(1) bin/signed > /dev/null 2>&1; $(TFSTOOL_RS) put $(1) bin/signed $(1).signed > /dev/null && rm -f $(1).signed
	@echo "$(1): $$(sort -u $(1).tosign | awk -F/ '{print $$NF}' | sort -u | wc -l) programs in /bin/signed, signed by $(if $(TAAJ_RELEASE_KEY),the release key,$(SIGNING_KEY).pub)"
endef
# put-trust DISK: the keys DISK trusts - this tree's build.pub, or with
# the release key (TAAJ_RELEASE_KEY) its root and certificate, checked
# first to certify the key that signs (pkgtool trusted --expect). Each
# replaces the other's files, so a kept disk moved from one to the other
# trusts one alone.
define put-trust
	@$(TFSTOOL_RS) rm $(1) packages/trusted/build.pub > /dev/null 2>&1; $(TFSTOOL_RS) rm $(1) packages/trusted/release.cert > /dev/null 2>&1; $(TFSTOOL_RS) rm $(1) packages/roots/release.pub > /dev/null 2>&1; true
	$(if $(TAAJ_RELEASE_KEY),@$(PKGTOOL) trusted --root $(TAAJ_RELEASE_ROOT) --cert $(SIGNING_KEY).cert --expect $(SIGNING_KEY).pub --policy hybrid > /dev/null \
	    && { $(TFSTOOL_RS) mkdir $(1) packages/roots > /dev/null 2>&1; true; } \
	    && $(TFSTOOL_RS) put $(1) packages/roots/release.pub $(TAAJ_RELEASE_ROOT) > /dev/null \
	    && $(TFSTOOL_RS) put $(1) packages/trusted/release.cert $(SIGNING_KEY).cert > /dev/null,@$(TFSTOOL_RS) put $(1) packages/trusted/build.pub $(SIGNING_KEY).pub > /dev/null)
endef
# sign-disk-for DISK NAME=FILE... (k106-rest-1): a test's own programs,
# which it or its script puts in DISK's /bin as NAME after the disk is
# made, signed into /bin/signed with the disk's other programs. The list
# names a program by its size and SHA-256, so the same bytes put there
# later by the script are signed as well as those make put there. NAME
# is a link to FILE in DISK.as, since sign-bin takes a file's own name.
define sign-disk-for
	@mkdir -p $(1).as && for pair in $(2); do [ -f "$${pair#*=}" ] || { echo "FAIL: no $${pair#*=} to sign for $(1) (build it first)" >&2; exit 1; }; ln -sfn "$$(realpath "$${pair#*=}")" "$(1).as/$${pair%%=*}" && echo "$(1).as/$${pair%%=*}" >> $(1).tosign || exit 1; done
	$(call sign-run-disk,$(1))
endef
# make-test-disk-from DISK USER_BIN C_BIN [BLOCKS] [APPS] [MKFS]: APPS (some of APP_PROGRAMS) go on too, MKFS is more
# options for mkfs (make-test-disk); the programs are those
# compiled for one CPU or the other; everything else is the same. The
# programs go in /bin (J55). 12 MiB (16 MiB since sysinfo-1), TEST_DISK_BLOCKS: at 4 MiB the boot test's
# session left 9 blocks of 1024 once libc had regex (the test-disk-8m
# journal entry), and every C program carries libc; at 8 MiB what is put
# on it took 1931 of 2048 blocks, and after K117 (every program that
# draws text carries the shaper and Unicode's tables: 1.2 MB more) the
# boot test's session had no room left to write (bug 11 of K117's
# entry). BLOCKS, if given, is
# more: the disks that also hold the web site and its 1 MiB big.bin
# (make-http-disk) are HTTP_DISK_BLOCKS - at 2048 they started with 37
# blocks free, the crash reports and logs a test writes filled them, and
# fs ended in the middle of a download (the fix-kill64 journal entry).
# 16 MiB since 2026-12-09 (sysinfo-1, agreed with TheJat-WSL in the
# mailbox): that night's branches add programs to every test disk -
# sysinfo and lsdev here, volume and temp on others - and 12 MiB had
# about 260 blocks free once its files were on, near TEST_DISK_MIN_FREE.
# The ahci, nvme, usb and aarch64-pci tests check the size the drivers
# read (32768 sectors, 16 MiB) and moved with it.
# 16 MiB since night-b3 (2026-12-12): at 12 MiB its branches (sh-1,
# git-1, ninja-1 - more of libc in every C program, about 50 KiB a tool,
# 98 KiB in sh) left a new x86 disk 35 blocks free before its time
# zones, whose put then failed ("put: not found": no room for the
# directory), and AArch64's 189, under TEST_DISK_MIN_FREE. The ahci,
# nvme, usb and aarch64-pci tests work the size they check out from the
# image.
# 32 MiB since night-c1 (2026-12-13): the C programs grew again (signals
# of each thread's own, jobs), and the boot test's disk had 72 of its
# 4096 blocks free at its end - clib's files, its index and its 1 MiB to
# map were refused. Still a power of two, as QEMU wants an SD card's size.
# 64 MiB since mak-hand-1 (2027-01-02): every MaK-WSL branch together
# (pdf-1's viewer and renderer, Software, Contacts, smb, wg, backup,
# mdns, the installer's window, ...) brought the disk programs to
# 16875056 bytes and the C programs to 14893464, past 32 MiB with their
# packages: boot64-test's pkgtool stopped at "bin/xargs: no free
# blocks". Still a power of two, for the SD cards.
TEST_DISK_BLOCKS = 16384
# The three boot tests' disks (boot64, boot64-uefi, aarch64's: the long
# session of TEST_KEYS, which writes the most): 16 MiB. At 12 MiB, in the
# night test of 2026-12-05, main's boot test started with 325 blocks free
# and was down to 53 by its end; with shell-3's less and help pages it
# started with 291 and had 34 when clib wrote its files - every one of
# them FAILED, and `cat` read no typed line. The two std tests (std64,
# aarch64-std) use it too: they put rusthello (1.1 MiB) on a disk that
# already holds every program, and with shell-3's the x86 one had too
# little room left ("put: no free blocks"). The other tests' disks were
# 12 MiB then; they are 16 MiB too since night-b3 (TEST_DISK_BLOCKS).
# EXPECT_DISK's size line is worked out from this.
# 32 MiB since night-c1, as the others (above).
# 64 MiB since mak-hand-1, as TEST_DISK_BLOCKS (above).
BOOT_TEST_DISK_BLOCKS = 16384
# The disks the loader and kernel are put on as /boot (`put-boot`:
# ab64-test, install64-test): 24 MiB. At 16 MiB, every program and a 5 MB
# kernel left 42 blocks, and arch-k205's kernel (five levels, any page
# size) did not fit beside them: "put: no free blocks" (its night test,
# 2026-12-06).
# 32 MiB since night-c1: never less than the others' (TEST_DISK_BLOCKS).
# 48 MiB since full-1222: every program left about 3000 blocks, and the
# 12.3 MB kernel needs about 3005 - satainstall64-test's "put: no free
# blocks" (2026-12-20). keyring64 and aarch64-keyring put only pkg and fit.
# 64 MiB since stack-batch-2: the programs came to 31.5 MB (crypto-fast's
# crypto at opt-level 3) and kernel.elf, which carries the boot's
# programs, to 20.8 MB - about 7700 and 5100 blocks, past 12288: "put: no
# free blocks" in handtest64, satainstall64, install64, stickinstall64
# and ab64 (its full test, 2026-12-30).
BOOT_PUT_DISK_BLOCKS = 16384
# The least a test disk may have free once its files are on it, in 4 KiB
# blocks (tools/disk-room.sh, checked where each disk is made and after
# put-boot): 768 KiB. Measured on 2026-12-07: a new 12 MiB disk had 262
# blocks free and its tests used up to about 90; the 16 MiB boot disk
# 1286, of which its long session used about 290; the 24 MiB /boot disks
# 2053 with the loader and kernel. A disk below this fails at once, with
# its numbers, instead of a test failing in its middle. 640 KiB since
# query-1 (2026-12-09): with `query` and `index` the 12 MiB disks had 190
# blocks free, under the 192 first chosen - still twice the 90 a test
# was measured to use. The next program put on every disk needs them
# bigger (TEST_DISK_BLOCKS; ahci, nvme, usb and aarch64-pci-test say
# their size).
TEST_DISK_MIN_FREE = 160
# The time zones a test disk has (J103), and a run disk: the zones in use,
# one or more for every offset there is. tools/put-zoneinfo.sh DISK, with
# no zones, puts the whole database (435 zones, 3.5 MiB).
TZ_TEST_ZONES = UTC Asia/Kolkata America/New_York Europe/London
TZ_RUN_ZONES  = UTC Etc/UTC Europe/London Europe/Dublin Europe/Lisbon Europe/Paris Europe/Berlin Europe/Madrid Europe/Rome \
                Europe/Amsterdam Europe/Stockholm Europe/Warsaw Europe/Athens Europe/Helsinki Europe/Istanbul Europe/Moscow \
                Africa/Cairo Africa/Lagos Africa/Johannesburg Africa/Nairobi Africa/Casablanca Asia/Dubai Asia/Tehran \
                Asia/Karachi Asia/Kolkata Asia/Kathmandu Asia/Dhaka Asia/Bangkok Asia/Jakarta Asia/Shanghai Asia/Hong_Kong \
                Asia/Singapore Asia/Taipei Asia/Seoul Asia/Tokyo Australia/Perth Australia/Adelaide Australia/Brisbane \
                Australia/Sydney Pacific/Auckland Pacific/Honolulu America/Anchorage America/Los_Angeles America/Denver \
                America/Phoenix America/Chicago America/New_York America/Toronto America/Halifax America/St_Johns \
                America/Mexico_City America/Bogota America/Lima America/Santiago America/Sao_Paulo \
                America/Argentina/Buenos_Aires Atlantic/Reykjavik Pacific/Chatham
define make-test-disk-from
	@rm -f $(1) && $(TFSTOOL_RS) mkfs $(1) $(or $(4),$(TEST_DISK_BLOCKS)) $(6) > /dev/null && truncate -s $$(( $(or $(4),$(TEST_DISK_BLOCKS)) * 4096 )) $(1)
	@printf 'Hello from the host\n' > $(1).welcome && $(TFSTOOL_RS) put $(1) welcome $(1).welcome > /dev/null
	@# The programs, as packages (J100): one each, bin/NAME and its
	@# manifest, signed with this tree's key and installed - each
	@# recorded in var/packages.
	@rm -rf $(1).packages
	@$(PKGTOOL) programs $(1).packages --key $(SIGNING_KEY).seed --version $(PACKAGE_VERSION) --bin $(2) --manifests user/manifests $(DISK_PROGRAMS) $(5)
	@$(PKGTOOL) programs $(1).packages --key $(SIGNING_KEY).seed --version $(PACKAGE_VERSION) --bin $(3) --manifests user/manifests $(C_PROGRAMS)
	@# Installed in the order make lists them (byte order, $$(sort)), not
	@# a glob's: a shell may sort a glob by the locale's collation, and the
	@# order is where each file lands (repro-2).
	@$(PKGTOOL) install $(1) --trust $(SIGNING_KEY).pub $(addprefix $(1).packages/,$(addsuffix .pkg,$(sort $(DISK_PROGRAMS) $(5) $(C_PROGRAMS)))) > /dev/null
	@rm -rf $(1).packages
	@# Signed programs (K106): the key the machine trusts - this tree's,
	@# which signed the packages above - and /bin/signed, every program
	@# just put in /bin, its size and SHA-256, signed by it. A program the
	@# list does not name runs with no names.
	@# k106-rest-1: through sign-run-disk, the one signing step, from
	@# DISK.tosign, so that a test's own programs put later (sign-disk-for)
	@# are signed into the same list.
	@printf '%s\n' $(addprefix $(2)/,$(DISK_PROGRAMS) $(5)) $(addprefix $(3)/,$(C_PROGRAMS)) > $(1).tosign
	$(call sign-run-disk,$(1))
	@head -c 300 $(2)/primes > $(1).broken && $(TFSTOOL_RS) put $(1) broken $(1).broken > /dev/null
	@seq 300 | sed 's/.*/line & of 300/' > $(1).long && $(TFSTOOL_RS) put $(1) long $(1).long > /dev/null
	@$(TFSTOOL_RS) mkdir $(1) docs > /dev/null && printf 'Read me, from the host\n' > $(1).readme \
	    && $(TFSTOOL_RS) put $(1) docs/readme $(1).readme > /dev/null
	@$(TFSTOOL_RS) mkdir $(1) tools > /dev/null && $(TFSTOOL_RS) put $(1) tools/given $(2)/given > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) tools/put-zoneinfo.sh $(1) $(TZ_TEST_ZONES) > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) tools/put-hosts.sh $(1)
	$(if $(filter yes,$(TEST_LIBC_PACKAGE) $(TEST_LIBC_DEV_PACKAGE)),$(call put-libc-package,$(1),$(3)/libc-$(PACKAGE_VERSION).pkg))
	$(if $(filter yes,$(TEST_LIBC_DEV_PACKAGE)),$(call put-libc-dev-package,$(1),$(3)/libc-dev-$(PACKAGE_VERSION).pkg))
	@TFSTOOL=$(TFSTOOL_RS) tools/disk-room.sh $(1) $(TEST_DISK_MIN_FREE)
endef
# put-boot DISK (K12, K134): the UEFI loader and the kernel in /boot on
# a disk, for `install` to put on the EFI system partition of the disk
# it installs on - a system started from a CD cannot read the CD. 3.4
# MiB: only the stick (an installer's medium), the installer's test
# disk, and a run disk asked for with RUN_DISK_BOOT=yes have them.
# The BIOS loader's three pieces too (K134's BIOS half): `install`
# writes them in the gap before the EFI partition.
define put-boot
	@$(TFSTOOL_RS) mkdir $(1) boot > /dev/null 2>&1; true
	@for file in BOOTX64.EFI kernel.elf kernel.elf.sig mbr.bin diskboot.bin stage2.bin; do $(TFSTOOL_RS) rm $(1) boot/$$file > /dev/null 2>&1; done; true
	@$(TFSTOOL_RS) put $(1) boot/BOOTX64.EFI $(UEFI_EFI) > /dev/null \
	    && $(TFSTOOL_RS) put $(1) boot/kernel.elf $(ISO64_DIR)/kernel/kernel.elf > /dev/null \
	    && $(TFSTOOL_RS) put $(1) boot/kernel.elf.sig $(KERNEL64_SIG) > /dev/null \
	    && $(TFSTOOL_RS) put $(1) boot/mbr.bin $(MBR_BIN) > /dev/null \
	    && $(TFSTOOL_RS) put $(1) boot/diskboot.bin $(DISKBOOT_BIN) > /dev/null \
	    && $(TFSTOOL_RS) put $(1) boot/stage2.bin $(STAGE2_BIN) > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) tools/disk-room.sh $(1) $(TEST_DISK_MIN_FREE)
endef
# make-test-disk DISK [BLOCKS] [APPS] [MKFS]: APPS, some of APP_PROGRAMS;
# MKFS, more options for tfstool's mkfs (crypt-root64-test's
# --encrypt=users, with TFSTOOL_USER and TFSTOOL_PASSWORD_FILE exported
# for every tfstool and pkgtool line after it).
define make-test-disk
	$(call make-test-disk-from,$(1),$(USER_BIN),$(C_BIN),$(2),$(3),$(4))
endef
# The disks with the web site on them (make-http-disk).
# 20 MiB since night-b3: a test disk's 4096 and the site and big.bin
# on top (TEST_DISK_BLOCKS).
# 80 MiB since mak-hand-1: a test disk's 64 MiB (TEST_DISK_BLOCKS)
# and the site on top.
HTTP_DISK_BLOCKS = 20480

# The disk `make run64` attaches: a 16 MiB TaajFS volume that is kept
# from one run to the next, so files written in the OS are still there.
# Made on first use; the programs on it are replaced with the ones just
# built every time.
RUN_DISK     = $(BUILD_DIR)/taaj-disk.img
# How many 4 KiB blocks a new run disk has: 32768 is 128 MiB. What
# run-disk puts on it took 7230 blocks (28 MiB) on 2026-12-04 - the
# programs, time zones, fonts, the site, TCC and its C library - so the
# 4096 (16 MiB) it was made with no longer held it: a new disk failed
# with "put: no free blocks" (a disk made earlier is filled again in
# place, and never showed it). 128 MiB leaves room for files written in
# the OS; the file is sparse, so the room costs nothing until used. The
# LLVM disk (llvm-put) has more. 65536 (256 MiB) from k230-llvmpipe-1:
# glspin with llvmpipe and LLVM in it is 54 MB, and a new 128 MiB disk
# ran out ("put: no free blocks"); a run disk made smaller before is
# grown to it in place (tfstool grow), files kept.
RUN_DISK_BLOCKS = 65536
# How the disk is attached: a virtio disk (blk drives it), `make run64
# RUN_DISK_BUS=sata` - a SATA disk on an AHCI controller (ahci drives
# it) - RUN_DISK_BUS=nvme, an NVMe one (nvme drives it), or
# RUN_DISK_BUS=usb, a USB stick on an xHCI controller (usb drives it).
RUN_DISK_BUS ?= virtio
ifeq ($(RUN_DISK_BUS),sata)
RUN_DISK_ARGS = -drive file=$(RUN_DISK),format=raw,if=none,id=disk0 -device ahci,id=sata -device ide-hd,drive=disk0,bus=sata.0
else ifeq ($(RUN_DISK_BUS),nvme)
RUN_DISK_ARGS = -drive file=$(RUN_DISK),format=raw,if=none,id=disk0 -device nvme,serial=taaj0001,drive=disk0
else ifeq ($(RUN_DISK_BUS),usb)
RUN_DISK_ARGS = -device qemu-xhci,id=xhci -drive file=$(RUN_DISK),format=raw,if=none,id=disk0 -device usb-storage,bus=xhci.0,drive=disk0
else
RUN_DISK_ARGS = -drive file=$(RUN_DISK),format=raw,if=none,id=disk0 -device virtio-blk-pci,drive=disk0
endif
# And the network card: on QEMU's own little network ("user"), which
# needs nothing from the host. `make run64 RUN_NET=` for a machine
# without a card; `make run64 RUN_NIC=e1000` (or e1000e) for an Intel
# card in place of the virtio one (e1000 drives it).
RUN_NIC      ?= virtio-net-pci
RUN_NET      = -netdev user,id=n0 -device $(RUN_NIC),netdev=n0
# And USB: `make run64 RUN_USB=yes` adds an xHCI controller with a
# keyboard and a mouse on it (usb drives them; type in QEMU's window,
# and click in it to give it the mouse). Or RUN_USB_ARGS for other
# devices: `RUN_USB_ARGS="-device qemu-xhci,id=xhci -device usb-kbd,bus=xhci.0"`.
RUN_USB      ?= no
# (With RUN_DISK_BUS=usb the controller is there already.)
ifeq ($(RUN_USB),yes)
RUN_USB_ARGS ?= $(if $(filter usb,$(RUN_DISK_BUS)),,-device qemu-xhci,id=xhci) -device usb-kbd,bus=xhci.0 -device usb-mouse,bus=xhci.0
endif
# The public web's roots (https-roots-1): Mozilla's, as the host's
# ca-certificates gave them (tls/roots/README), each the tls crate reads
# and current today written as DER by its example `roots`; put in
# /etc/tls of the run disks (tools/put-roots.sh), which browse and git's
# HTTPS trust.
ROOTS_PEM = tls/roots/mozilla.pem
ROOTS_DIR = $(BUILD_DIR)/roots
# Current at the commit's time (SOURCE_DATE_EPOCH; repro-2), not the
# day of the build: one commit, one set of roots. A root that expires
# after the commit stays in the set, and TLS refuses it then by its dates.
$(ROOTS_DIR)/.made: $(ROOTS_PEM) tls/examples/roots.rs tls/src/x509.rs
	@rm -rf $(ROOTS_DIR) && mkdir -p $(ROOTS_DIR)
	@cd tls && cargo run -q --release --example roots -- $(CURDIR)/$(ROOTS_PEM) $(CURDIR)/$(ROOTS_DIR) $(SOURCE_DATE_EPOCH)
	@touch $@
roots: $(ROOTS_DIR)/.made
.PHONY: roots

# RUN_DISK_BOOT=yes (the stick sets it): /boot too (put-boot), the
# loader and kernel `install` puts on a disk (K12). It needs iso64 built.
RUN_DISK_BOOT ?= no
# The base libc package (K216 step 6, shlib-12; LIBC_PKG_X86 below):
# which disks have it: the run disk, yes (dynamic programs run on the
# machine one uses); the tests' disks only when asked, since 2 MB more
# on every one of them needs room checked first (TEST_DISK_MIN_FREE) -
# the imaged tests put it on their own.
RUN_LIBC_PACKAGE  ?= yes
TEST_LIBC_PACKAGE ?= no
# The libc-dev package (libc-dev-1; LIBC_DEV_PKG_X86 below), what clang
# with no flags compiles and links with: on the run disk with libc (a
# developer works on the machine one uses: M4); on the tests' disks
# only when asked, a switch of its own - 4 MB more (libc.a, 3.5 MB, and
# the headers), which only a test that compiles on TheTaaJ needs. It
# brings libc with it, which it needs.
TEST_LIBC_DEV_PACKAGE ?= no
# RUN_LIBC_PACKAGE brings, beside libc and libc-dev, the shared C++
# runtime's two packages, libunwind and libc++ (k216-shared-7,
# cxx-package64; small-tools-1): about 1.3 MB more. The same four go on
# AArch64's run disk (run-aarch64-disk).
# vplay, the film player, on the run disks wherever FFmpeg builds
# (k236-video-3; put-vplay below, by vplay64's rules).
VPLAY ?= yes

run-disk: $(SAMPLES_MADE) user64 cprogs64 taajui64 pdpmake64 tcc64 cxx64 zlib64 nasm64 git64 $(IPADIC_WORDS) $(if $(filter 1 yes,$(NETSURF)),netsurf64) $(if $(filter 1 yes,$(VPLAY)),vplay64-for-disk) tfstool-rs roots terminfo-package64 locale-package64 $(if $(filter yes,$(RUN_DISK_BOOT)),iso64) $(if $(filter yes,$(RUN_LIBC_PACKAGE)),libc-package64 libc-dev-package64 cxx-package64)
	@[ -f $(RUN_DISK) ] || { $(TFSTOOL_RS) mkfs $(RUN_DISK) $(RUN_DISK_BLOCKS) > /dev/null && truncate -s $$(($(RUN_DISK_BLOCKS) * 4096)) $(RUN_DISK) \
	    && echo "Made a new disk: $(RUN_DISK)"; }
	@# The volume's own size (fsck's "N of TOTAL blocks in use"), not the
	@# file's: grown only if smaller, and only a volume that checks clean.
	@check=$$($(TFSTOOL_RS) fsck $(RUN_DISK) 2>&1) \
	    || { echo "$$check" | tail -3; echo "run-disk: $(RUN_DISK) does not check clean: repair it with \`$(TFSTOOL_RS) fsck $(RUN_DISK) --repair\` (or remove it for a new one)"; exit 1; }; \
	total=$$(echo "$$check" | sed -n 's/.* of \([0-9][0-9]*\) blocks in use.*/\1/p' | tail -1); \
	[ -n "$$total" ] || { echo "run-disk: tfstool fsck did not say $(RUN_DISK)'s size"; exit 1; }; \
	if [ "$$total" -lt $(RUN_DISK_BLOCKS) ]; then $(TFSTOOL_RS) grow $(RUN_DISK) $(RUN_DISK_BLOCKS) || exit 1; fi
	@rm -f $(RUN_DISK).tosign $(RUN_DISK).topack
	@for program in $(DISK_PROGRAMS) $(APP_PROGRAMS) $(PAGED_DISK_PROGRAMS); do \
	    $(call put-signed-program,$(RUN_DISK),$$program,$(USER_BIN)/$$program) || exit 1; \
	done
	@for program in $(C_PROGRAMS) $(if $(filter yes,$(HAVE_CC)),$(C_APP_PROGRAMS)); do \
	    $(call put-signed-program,$(RUN_DISK),$$program,$(C_BIN)/$$program) || exit 1; \
	done
	@TFSTOOL=$(TFSTOOL_RS) tools/put-zoneinfo.sh $(RUN_DISK) $(TZ_RUN_ZONES)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-hosts.sh $(RUN_DISK)
	@# The developer's disk has the machine's sshd on at boot (sshd-boot-1,
	@# the user's decision of 2026-12-22): /etc/init/enabled, put once - a
	@# `service disable sshd` on it is kept. Not on a stick (RUN_DISK_BOOT=yes):
	@# it is booted on other machines and installed from, and an installed
	@# machine starts with sshd off (install leaves the file out as well).
ifneq ($(RUN_DISK_BOOT),yes)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-enabled.sh $(RUN_DISK) sshd
endif
	@TFSTOOL=$(TFSTOOL_RS) tools/put-roots.sh $(RUN_DISK) $(ROOTS_DIR)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-fonts.sh $(RUN_DISK)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-samples.sh $(RUN_DISK) $(SAMPLES_DIR)
	@# TERM=taaj's entry, at /system/share/terminfo (term-taaj-1).
	$(call put-terminfo-package,$(RUN_DISK))
	$(call put-locale-package,$(RUN_DISK))
	$(call put-site,$(RUN_DISK))
	$(call put-complete,$(RUN_DISK))
ifeq ($(RUN_DISK_BOOT),yes)
	$(call put-boot,$(RUN_DISK))
	@# The menu for use (boot-11): `install` copies /boot/menu.cfg to the ESP. Not in put-boot: the tests' disks keep none.
	$(call use-menu,$(RUN_DISK).menu)
	@$(TFSTOOL_RS) rm $(RUN_DISK) boot/menu.cfg > /dev/null 2>&1; true
	@$(TFSTOOL_RS) put $(RUN_DISK) boot/menu.cfg $(RUN_DISK).menu > /dev/null && rm -f $(RUN_DISK).menu
endif
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-tcc.sh $(RUN_DISK) $(TCC_X86_DIR) $(LIBC_A)
	@echo "$(TCC_X86_DIR)/tcc" >> $(RUN_DISK).tosign
	@TFSTOOL=$(TFSTOOL_RS) tools/put-zlib.sh $(RUN_DISK) $(C_BIN)/libz.a
	@TFSTOOL=$(TFSTOOL_RS) tools/put-sources.sh $(RUN_DISK) x86_64 $(TCC_X86_DIR)
	@for program in $(CXX_PROGRAMS); do \
	    $(call put-signed-program,$(RUN_DISK),$$program,$(CXX_X86_DIR)/bin/$$program) || exit 1; \
	done
	@$(call put-signed-program,$(RUN_DISK),make,$(C_BIN)/make)
	@$(call put-signed-program,$(RUN_DISK),nasm,$(NASM_X86_DIR)/nasm)
	@$(call put-signed-program,$(RUN_DISK),ndisasm,$(NASM_X86_DIR)/ndisasm)
	@# git (K260) and TheTaaJ's own remote helpers for its http(s)
	@# addresses: git on the disk a machine is run from (git-disk-1).
	@$(call put-signed-program,$(RUN_DISK),git,$(GIT_X86_DIR)/git)
	@$(call put-signed-program,$(RUN_DISK),git-remote-http,$(USER_BIN)/git-remote-http)
	@$(call put-signed-program,$(RUN_DISK),git-remote-https,$(USER_BIN)/git-remote-https)
	@# NetSurf (K235, k235-window-1): `netsurf file:///PATH` in a
	@# terminal shows the page in a window - its manifest gives it the
	@# windows and the files to read - with its resources in
	@# /share/netsurf, where it looks for them. About 4 MB. Only if it is
	@# built already, or with NETSURF=1 (which builds it first): building
	@# it downloads its source and needs gperf, too much for every run64.
	@if [ -f $(NETSURF_X86_DIR)/netsurf ] && [ -f $(NETSURF_X86_DIR)/res/Messages ]; then \
	    $(call put-signed-program,$(RUN_DISK),netsurf,$(NETSURF_X86_DIR)/netsurf) && \
	    TFSTOOL=$(TFSTOOL_RS) tools/put-netsurf.sh $(RUN_DISK) $(NETSURF_X86_DIR)/res || exit 1; \
	else echo "run-disk: NetSurf not built (make netsurf64): left out"; fi
	@# glspin (K230, mesa-3): Mesa's OpenGL in a window, a turning cube
	@# (`glspin` in a terminal). 13 MB, static (54 MB with llvmpipe,
	@# k230-llvmpipe-1): only if Mesa is built
	@# already (make mesa64), as NetSurf - its first build is long.
	@if [ -f $(MESA_X86_DIR)/glspin ]; then \
	    $(call put-signed-program,$(RUN_DISK),glspin,$(MESA_X86_DIR)/glspin) || exit 1; \
	else echo "run-disk: Mesa not built (make mesa64): glspin left out"; fi
	@# sc (K236's office part, office-1): the spreadsheet calculator in
	@# a terminal, psc to make a CSV into its file, and its tutorial in
	@# /share/sc. Only if built already (make sc64), as NetSurf.
	@if [ -f $(SC_X86_DIR)/sc ] && [ -f $(SC_X86_DIR)/psc ]; then \
	    $(call put-signed-program,$(RUN_DISK),sc,$(SC_X86_DIR)/sc) && \
	    $(call put-signed-program,$(RUN_DISK),psc,$(SC_X86_DIR)/psc) && \
	    { $(TFSTOOL_RS) mkdir $(RUN_DISK) share > /dev/null 2>&1; $(TFSTOOL_RS) mkdir $(RUN_DISK) share/sc > /dev/null 2>&1; \
	      $(TFSTOOL_RS) rm $(RUN_DISK) share/sc/tutorial.sc > /dev/null 2>&1; \
	      $(TFSTOOL_RS) put $(RUN_DISK) share/sc/tutorial.sc $(SC_X86_DIR)/tutorial.sc > /dev/null; } || exit 1; \
	else echo "run-disk: sc not built (make sc64): left out"; fi
	@# WordGrinder (office-wg-1): the word processor in a terminal. Only
	@# if built already (make wordgrinder64), as sc.
	@if [ -f $(WG_X86_DIR)/wordgrinder ]; then \
	    $(call put-signed-program,$(RUN_DISK),wordgrinder,$(WG_X86_DIR)/wordgrinder) || exit 1; \
	else echo "run-disk: WordGrinder not built (make wordgrinder64): left out"; fi
	@# docread (office-docread-1): .odt/.docx as Markdown or text. Only
	@# if built already (make docread64), as WordGrinder.
	@if [ -f $(DOCREAD_X86_DIR)/docread ]; then \
	    $(call put-signed-program,$(RUN_DISK),docread,$(DOCREAD_X86_DIR)/docread) || exit 1; \
	else echo "run-disk: docread not built (make docread64): left out"; fi
	$(call put-vplay,$(RUN_DISK),$(VPLAY_X86_DIR)/vplay)
	@# SSH both ways (K185): ssh to another machine, and sshd for one to
	@# come in (sshd-2; M4's manual test begins with it).
	@$(call put-signed-program,$(RUN_DISK),ssh,$(USER_BIN)/ssh)
	@$(call put-signed-program,$(RUN_DISK),sshd,$(USER_BIN)/sshd)
	@clang $(TAAJ_CFLAGS) -c $(THREADS_C) -o $(C_BIN)/threads.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/threads.o $(LIBC_A) -o $(C_BIN)/threads
	@$(call put-signed-program,$(RUN_DISK),threads,$(C_BIN)/threads)
	@clang $(TAAJ_CFLAGS) -c $(BIGMEM_C) -o $(C_BIN)/bigmem.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/bigmem.o $(LIBC_A) -o $(C_BIN)/bigmem
	@$(call put-signed-program,$(RUN_DISK),bigmem,$(C_BIN)/bigmem)
	@clang $(TAAJ_CFLAGS) -c $(BASICS_C) -o $(C_BIN)/basics.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/basics.o $(LIBC_A) -o $(C_BIN)/basics
	@$(call put-signed-program,$(RUN_DISK),basics,$(C_BIN)/basics)
	@clang $(TAAJ_CFLAGS) -c $(GROUND_C) -o $(C_BIN)/ground.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/ground.o $(LIBC_A) -o $(C_BIN)/ground
	@$(call put-signed-program,$(RUN_DISK),ground,$(C_BIN)/ground)
	@clang $(TAAJ_CFLAGS) $(ZLIB_CFLAGS) -c $(GROUND2_C) -o $(C_BIN)/ground2.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/ground2.o $(C_BIN)/libz.a $(LIBC_A) -o $(C_BIN)/ground2
	@$(call put-signed-program,$(RUN_DISK),ground2,$(C_BIN)/ground2)
	@clang $(TAAJ_CFLAGS) -c $(HANDLES_C) -o $(C_BIN)/handles.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/handles.o $(LIBC_A) -o $(C_BIN)/handles
	@$(call put-signed-program,$(RUN_DISK),handles,$(C_BIN)/handles)
	@clang $(TAAJ_CFLAGS) -c $(NAMESPACE_C) -o $(C_BIN)/namespace.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/namespace.o $(LIBC_A) -o $(C_BIN)/namespace
	@$(call put-signed-program,$(RUN_DISK),namespace,$(C_BIN)/namespace)
	@clang $(TAAJ_CFLAGS) -c $(AT_C) -o $(C_BIN)/at.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/at.o $(LIBC_A) -o $(C_BIN)/at
	@$(call put-signed-program,$(RUN_DISK),at,$(C_BIN)/at)
	@clang $(TAAJ_CFLAGS) -c $(TMP_C) -o $(C_BIN)/tmptest.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/tmptest.o $(LIBC_A) -o $(C_BIN)/tmptest
	@clang $(TAAJ_CFLAGS) -c $(DEV_C) -o $(C_BIN)/devtest.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/devtest.o $(LIBC_A) -o $(C_BIN)/devtest
	@clang $(TAAJ_CFLAGS) -c $(PROC_C) -o $(C_BIN)/proctest.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/proctest.o $(LIBC_A) -o $(C_BIN)/proctest
	@$(call put-signed-program,$(RUN_DISK),tmptest,$(C_BIN)/tmptest)
	@$(call put-signed-program,$(RUN_DISK),devtest,$(C_BIN)/devtest)
	@$(call put-signed-program,$(RUN_DISK),proctest,$(C_BIN)/proctest)
	@clang $(TAAJ_CFLAGS) -c $(PAGES_C) -o $(C_BIN)/pages.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/pages.o $(LIBC_A) -o $(C_BIN)/pages
	@$(call put-signed-program,$(RUN_DISK),pages,$(C_BIN)/pages)
ifeq ($(RUN_LIBC_PACKAGE),yes)
	$(call put-libc-package,$(RUN_DISK),$(LIBC_PKG_X86))
	$(call put-libc-dev-package,$(RUN_DISK),$(LIBC_DEV_PKG_X86))
	@# The shared C++ runtime (k216-shared-7's packages; small-tools-1):
	@# libunwind.so and libc++.so at /system/lib, for C++ programs linked
	@# with them (-pie ... -lc++ -lunwind, as cxx-shared64 links).
	$(call put-store-package,$(RUN_DISK),$(LIBUNWIND_PKG_X86),libunwind)
	$(call put-store-package,$(RUN_DISK),$(LIBCXX_PKG_X86),libc++)
endif
endif
	@$(call put-signed-program,$(RUN_DISK),threadcheck,$(USER_BIN)/threadcheck)
	$(call install-run-packages,$(RUN_DISK))
ifeq ($(HAVE_CC),yes)
	@# notes, libtaajui's demo (k275-capi-1): in /bin, and its menu entry
	@# in a package of its own, as an application installed later has.
	@# Put as put-notes puts it, not through put-signed-program: since
	@# J100 that makes every program a package named after it, and the
	@# menu entry's package is already called notes (stack-night-1).
	@$(TFSTOOL_RS) rm $(RUN_DISK) bin/notes > /dev/null 2>&1; $(TFSTOOL_RS) put $(RUN_DISK) bin/notes $(C_BIN)/notes > /dev/null && echo "$(C_BIN)/notes" >> $(RUN_DISK).tosign
	$(call notes-package,$(C_BIN))
	$(call put-store-package,$(RUN_DISK),$(C_BIN)/notes-$(PACKAGE_VERSION).pkg,notes)
endif
	$(call sign-run-disk,$(RUN_DISK))

# The run disk made of packages (J100), checked: a disk as one kept
# from before J100 - a program make put there (no package's) and a
# program of the user's own in /bin - filled by run-disk twice, in
# place, as `make run64` does; then booted (tools/rundisk-test.sh). The
# disk is the test's own, never build/taaj-disk.img.
RUNDISK64_DIR  = $(BUILD_DIR)/rundisk64
RUNDISK64_DISK = $(RUNDISK64_DIR)/taaj-disk.img
.PHONY: rundisk64-test
rundisk64-test: iso64 user64 tfstool-rs
	@rm -rf $(RUNDISK64_DIR) && mkdir -p $(RUNDISK64_DIR)
	@$(TFSTOOL_RS) mkfs $(RUNDISK64_DISK) $(RUN_DISK_BLOCKS) > /dev/null && truncate -s $$(($(RUN_DISK_BLOCKS) * 4096)) $(RUNDISK64_DISK)
	@printf "a program of the user's own\n" > $(RUNDISK64_DIR)/mine
	@$(call put-program,$(RUNDISK64_DISK),ls,$(USER_BIN)/cat) && $(call put-program,$(RUNDISK64_DISK),mine,$(RUNDISK64_DIR)/mine)
	@$(MAKE) --no-print-directory run-disk RUN_DISK=$(RUNDISK64_DISK) > $(RUNDISK64_DIR)/first.make 2>&1 || { tail -30 $(RUNDISK64_DIR)/first.make; exit 1; }
	@$(MAKE) --no-print-directory run-disk RUN_DISK=$(RUNDISK64_DISK) > $(RUNDISK64_DIR)/second.make 2>&1 || { tail -30 $(RUNDISK64_DIR)/second.make; exit 1; }
	@sh tools/rundisk-test.sh $(ISO64_IMG) $(RUNDISK64_DISK) $(RUNDISK64_DIR) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS) $(PKGTOOL) $(USER_BIN)
	@echo "rundisk64-test passed"

# One C program of your own, built and put on that disk (close QEMU
# first: the disk is its while it runs):
#   make cput C=name          (the program is libc/programs/name.c)
# The whole recipe, and how to build one that is not in libc/programs
# at all, is in docs/c-programs.md.
cput: run-disk
	@[ -n "$(C)" ] || { echo "usage: make cput C=name   (builds libc/programs/name.c and puts it on $(RUN_DISK))"; exit 1; }
	@[ -f $(LIBC_DIR)/programs/$(C).c ] || { echo "cput: there is no $(LIBC_DIR)/programs/$(C).c"; exit 1; }
	@$(MAKE) --no-print-directory cprogs64 C_PROGRAMS=$(C)
	@rm -f $(RUN_DISK).topack
	@$(call put-signed-program,$(RUN_DISK),$(C),$(C_BIN)/$(C))
	$(call install-run-packages,$(RUN_DISK))
	$(call sign-run-disk,$(RUN_DISK))
	@echo "$(C) is on $(RUN_DISK): make run64, and type $(C)"

# The UEFI loader needs Clang and lld (`sudo apt install clang lld`).
# Without them the ISO is built BIOS-only, and says so.
UEFI_DIR     = bootloader/src/boot/uefi
UEFI_EFI     = $(BOOTLOADER_BUILD_DIR)/uefi/BOOTX64.EFI
ESP64_IMG    = $(ISO64_DIR)/efiboot.img
HAVE_CLANG  := $(shell command -v clang >/dev/null && command -v lld-link >/dev/null && echo yes)
MKFS_FAT     = /usr/sbin/mkfs.fat
# QEMU's UEFI firmware, from the ovmf package.
OVMF         = /usr/share/ovmf/OVMF.fd

# crypto's audited C (K177), as libtaaj_audited.a for each kind of code:
# x86_64, aarch64 and riscv64 (TheTaaJ's programs, libc, std programs)
# and host (the host's tests and tools) - tools/crypto-c.sh's commands,
# in build/crypto-c/KIND, made before cargo runs. crypto names the archive
# (src/audited.rs) and the builds' rustflags say where it is (-L
# native=build/crypto-c/KIND: user/ and libc/.cargo/config.toml, the
# host's in .cargo/config.toml, the std programs' RUSTFLAGS). Until
# buildrs-1 crypto/build.rs compiled it; no build script any more
# because cargo hashes the builder's name into a build script's crate
# and from there into every program (TheTaaJ, building its own, made 159
# of 200 other than make's: the buildrs-1 journal entry). Cargo does not
# see a library it only links change, as it saw the build script's
# rerun-if-changed: when the archive's bytes change, src/audited.rs is
# touched, so that every crate built with it is built again. Not when
# it is first made: each kind's first archive would build every other
# kind's crates again (and a crypto built before it was built with the
# same C, the archive's inputs being in the tree). RISC-V's is
# compiled under user-riscv64's PATH (the system's clang: below).
# (CRYPTO_C_DIR and CRYPTO_C_INPUTS are set at the top: tfstool-rs,
# before here, names the archive as a prerequisite.)
$(CRYPTO_C_DIR)/%/libtaaj_audited.a: $(CRYPTO_C_INPUTS)
	@mkdir -p $(@D)
	@echo "  CC AR   crypto's audited C ($*): $@"
	@sh tools/crypto-c.sh $* $(CURDIR) $(abspath $(@D)) > $(@D)/crypto-c.sh
	@old=$$(cksum < $@ 2>/dev/null || true); \
	AR=$$(command -v llvm-ar || echo ar) sh $(@D)/crypto-c.sh > $(@D)/crypto-c.log 2>&1 || { cat $(@D)/crypto-c.log; exit 1; }; \
	[ -z "$$old" ] || [ "$$old" = "$$(cksum < $@)" ] || touch crypto/src/audited.rs
.PHONY: crypto-c-host
crypto-c-host: $(CRYPTO_C_DIR)/host/libtaaj_audited.a

# The service files and manifests built into init and the shell
# (user/services/list.rs, user/manifests/list.rs), read as init and the
# shell will (servicefile/tests/user_files.rs) and their lists checked
# against their directories, before every build of user/: a file they
# would refuse stops the build, not the boot (user/build.rs did this
# until buildrs-1).
.PHONY: user-files-check
# The build directory first, order-only (makefile-race-1): on a fresh
# tree with -j the log had nowhere to go, since buildrs-1 (91504ee83).
# k229-virgl-1 fixed the same (`make -j4 user64 iso64 cxx64` on a tree
# whose build/ was deleted) with a mkdir; the order-only one does it.
# The second run, which shows the test's own errors, starts in
# servicefile/ already - a second `cd servicefile` there failed.
user-files-check: | $(BUILD_DIR)
	@cd servicefile && cargo test --release -q --test user_files > /dev/null 2> $(CURDIR)/$(BUILD_DIR)/user-files-check.log \
	    || { cat $(CURDIR)/$(BUILD_DIR)/user-files-check.log; cargo test --release -q --test user_files; exit 1; }

# User programs come first: the kernel embeds them (kernel/kernel64/src/programs.rs).
user64: $(CRYPTO_C_DIR)/x86_64/libtaaj_audited.a user-files-check
	@echo "Building the user programs..."
	cd user && $(USER_CARGO) build --release

# libc.a is built again only when something it is made of is newer than
# its last build (FILE.stamp): the Rust half (cargo decides that), the C
# files and headers, this Makefile (the flags), thin-archive.py. And
# FILE.new replaces FILE only if it differs, so that a library that comes
# out byte for byte the same keeps its old time, and nothing linked with
# it - LLVM's tools, tcc, every C program - is linked again. Before,
# every make test64 built both libraries again, 8 and 16 seconds, and
# relinked all that (journal entry 138).
libc-stale = [ ! -f $(1).stamp ] || [ -n "$$(find $(LIBC_DIR)/c $(LIBC_DIR)/include $(2) Makefile tools/thin-archive.py -newer $(1).stamp -print -quit)" ]
replace-if-changed = if cmp -s $(1).new $(1); then rm -f $(1).new; else mv -f $(1).new $(1); fi; touch $(1).stamp

# The C library, and the C programs in libc/programs: each one file,
# compiled and linked with libc.a. To build one of your own:
#   make cprogs64 C_PROGRAMS=name      (with libc/programs/name.c)
# and copy build/c/name to the disk with tfstool put.
libc64: $(CRYPTO_C_DIR)/x86_64/libtaaj_audited.a
	@echo "Building the C library..."
	cd $(LIBC_DIR) && $(USER_CARGO) build --release
ifeq ($(HAVE_CC),yes)
	@if $(call libc-stale,$(LIBC_A),$(LIBC_RUST_A)); then \
	    mkdir -p $(C_BIN)/lib/libm $(C_BIN)/lib/musl && \
	    for part in $(LIBC_C_X86) $(LIBC_MEM_X86); do \
	        echo "  CC      libc/c/$$part.c"; \
	        clang $(TAAJ_CFLAGS) $(LIBC_PART_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; mem) echo -fno-builtin;; esac) -c $(LIBC_DIR)/c/$$part.c -o $(C_BIN)/lib/$$part.o || exit 1; \
	    done && \
	    cp $(LIBC_RUST_A) $(LIBC_A).new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE_X86) $(LIBC_A).new && \
	    ar rs $(LIBC_A).new $(addprefix $(C_BIN)/lib/,$(addsuffix .o,$(LIBC_C_X86) $(LIBC_MEM_X86))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(LIBC_A).new && \
	    { $(call replace-if-changed,$(LIBC_A)); }; \
	else echo "  libc.a is up to date"; fi
endif

cprogs64: libc64
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(C_BIN)
	@for program in $(C_PROGRAMS); do \
	    echo "  CC      $$program.c"; \
	    clang $(TAAJ_CFLAGS) -c $(LIBC_DIR)/programs/$$program.c -o $(C_BIN)/$$program.o || exit 1; \
	    ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/$$program.o $(LIBC_A) -o $(C_BIN)/$$program || exit 1; \
	done
	@$(HOST_CC) -std=c11 -O2 -Wall -Wextra -Werror $(LIBC_DIR)/programs/cwords.c -o $(CWORDS_HOST)
	@$(HOST_CC) -std=c11 -O2 -Wall -Wextra -Werror $(LIBC_DIR)/programs/cprimes.c -o $(CPRIMES_HOST)
else
	@echo "Clang or lld not found: no C programs (sudo apt install clang lld)"
endif

# The SDK (sdk-1, docs/design/sdk.md; the developer's guide docs/sdk.md):
# a standalone tarball with which an app is built, packaged, signed and
# run without this tree - build/sdk/taaj-sdk-VERSION-linux-x86_64.tar.xz.
# sdk/make-sdk.py puts it together from what the targets below build:
# the C sysroots (libc.a, libtaajui.a, the headers, user.ld) for x86_64
# and AArch64, the Rust facade generated from gui/toolkit.lock and the
# crates behind it as source, pkgtool and tfstool, and an image - the
# ISO and a disk made as the boot tests' are (no users: the desktop
# comes up with a terminal), its programs signed by this tree's key,
# whose private half never goes in. The toolkit's lock is checked
# against the sources first (toolkit_api). The host tools are built
# again with the remap wrapper as RUSTC_WRAPPER (not RUSTFLAGS, which
# would replace the top .cargo/config.toml's -L for the host crypto C):
# the tree's path would otherwise be in their panic strings, and
# make-sdk.py refuses any file holding it.
#   make sdk        the tarball, and its size
#   make sdk-test   unpacked and used where the tree cannot be read; two
#                   boots - run it under the test lock (sdk/sdk-test.sh)
#   make ddk-test   the DDK: the template driver through `taaj-sdk driver
#                   test`, a broken one failed; three boots (sdk/ddk-test.sh)
#   make ddk-topo-test  the template driver behind a root port, a switch, a
#                   bridge to conventional PCI and in a multi-function
#                   device; five boots (sdk/ddk-topo-test.sh)
SDK_VERSION      = $(shell cat sdk/VERSION)
SDK_DIR          = $(BUILD_DIR)/sdk
SDK_TARBALL      = $(SDK_DIR)/taaj-sdk-$(SDK_VERSION)-linux-x86_64.tar.xz
SDK_DISK         = $(SDK_DIR)/disk.img
# 64 MiB, sparse: the test disk's programs and room for apps.
SDK_DISK_BLOCKS  = 16384
SDK_TOOLS_TARGET = $(CURDIR)/$(SDK_DIR)/tools-target
# Outside the tree (sdk-test.sh hides ~/projects while it runs).
SDK_TEST_SCRATCH ?= /var/tmp/taaj-sdk-test-$(shell id -u)
.PHONY: sdk sdk-test ddk-test ddk-topo-test
sdk: iso64 cprogs64 taajui64 cprogs-aarch64 taajui-aarch64 tfstool-rs $(CRYPTO_C_DIR)/x86_64/libtaaj_audited.a $(CRYPTO_C_DIR)/aarch64/libtaaj_audited.a $(CRYPTO_C_DIR)/host/libtaaj_audited.a
ifneq ($(HAVE_CC),yes)
	@echo "ERROR: the SDK needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@echo "Building the SDK..."
	@cd gui && cargo test --release -q --test toolkit_api > /dev/null
	@mkdir -p $(SDK_DIR)
	cd tools/pkgtool && RUSTC_WRAPPER=$(CURDIR)/tools/rustc-remap.sh cargo build --release -q --target-dir $(SDK_TOOLS_TARGET)
	cd tools/tfstool-rs && RUSTC_WRAPPER=$(CURDIR)/tools/rustc-remap.sh cargo build --release -q --target-dir $(SDK_TOOLS_TARGET)
	$(call make-test-disk-from,$(SDK_DISK),$(USER_BIN),$(C_BIN),$(SDK_DISK_BLOCKS))
	@echo $(sort $(DISK_PROGRAMS) $(APP_PROGRAMS) $(C_PROGRAMS)) > $(SDK_DIR)/programs.txt
	@python3 -I sdk/make-sdk.py --root $(CURDIR) --out $(SDK_DIR) --iso $(ISO64_IMG) --disk $(SDK_DISK) \
	    --pkgtool $(SDK_TOOLS_TARGET)/release/pkgtool --tfstool $(SDK_TOOLS_TARGET)/release/tfstool --programs $(SDK_DIR)/programs.txt \
	    --commit $$(git rev-parse --short=12 HEAD)$$(git diff --quiet --ignore-submodules=dirty HEAD || echo -dirty) \
	    --epoch $$(git log -1 --format=%ct) --os-version $(PACKAGE_VERSION) \
	    --signing-seed $(SIGNING_KEY).seed --c-x86_64 $(C_BIN) --c-aarch64 $(C_A64_BIN) --crypto-c $(CRYPTO_C_DIR)

sdk-test: sdk
	@sdk/sdk-test.sh $(SDK_TARBALL) $(SDK_TEST_SCRATCH) $(SDK_DIR)/test-screens

# The DDK's proof (ddk-1, docs/design/ddk.md): the SDK unpacked where the
# tree cannot be read, the template driver made, built, signed and put
# through `taaj-sdk driver test` - every case passes; a broken variant
# must fail at the bad index. Three boots: run it under the test lock.
DDK_TEST_SCRATCH ?= /var/tmp/taaj-ddk-test-$(shell id -u)
ddk-test: sdk
	@sdk/ddk-test.sh $(SDK_TARBALL) $(DDK_TEST_SCRATCH)

# Packaged drivers behind bridges (ddk-2, docs/design/ddk.md "Isolation
# behind bridges"): the template driver behind a PCI Express root port
# (the whole harness); behind a switch whose downstream port has no ACS
# (QEMU's), behind a bridge to conventional PCI and in a multi-function
# device without ACS (each refused, saying why). Five boots, one at a time: run it in a boot slot.
DDK_TOPO_TEST_SCRATCH ?= /var/tmp/taaj-ddk-topo-test-$(shell id -u)
ddk-topo-test: sdk
	@sdk/ddk-topo-test.sh $(SDK_TARBALL) $(DDK_TOPO_TEST_SCRATCH)

# libtaajui (K275, k275-capi-1): the window toolkit for C programs -
# gui::ui's C names (gui/src/ui, libc/include/taaj/ui.h), a static
# library linked before libc.a:
#   ld.lld $(TAAJ_LDFLAGS) PROGRAM.o $(TAAJUI_LDLIBS) -o PROGRAM
# The crate (taajui/) is a Rust static library, so it carries its own
# copy of Rust's runtime (core, alloc, compiler_builtins) beside libc.a's.
# Two copies of the same names would clash at the link, so the archive
# is first linked into one object (ld.lld -r: its parts reach each
# other) and then every name in it is made local but taaj_ui_*
# (TAAJUI_PRIVATE): the program sees only the toolkit, and libtaajui
# reaches libc only through C names it leaves undefined (malloc, the
# windows of taaj/window.h, the clock). Debug information and LLVM's
# bitcode go, as from libc.a. The demo, notes (taajui/c/notes.c), is
# built with it; gui64-test and aarch64-gui-test drive it.
TAAJUI_DIR     = taajui
TAAJUI_A       = $(C_BIN)/libtaajui.a
TAAJUI_LDLIBS  = $(TAAJUI_A) $(LIBC_A)
TAAJUI_PRIVATE = --strip-debug --remove-section=.llvmbc --remove-section=.llvmcmd --wildcard --keep-global-symbol='taaj_ui_*'
NOTES_C        = $(TAAJUI_DIR)/c/notes.c
# taajui-archive RUST_A DIR: DIR/libtaajui.a from cargo's archive, replaced
# only if it changed (so nothing linked with it is linked again).
define taajui-archive
	@mkdir -p $(2)/taajui
	@ld.lld -r --whole-archive $(1) -o $(2)/taajui/taajui.o
	@$(LLVM_OBJCOPY) $(TAAJUI_PRIVATE) $(2)/taajui/taajui.o
	@rm -f $(2)/libtaajui.a.new && ar rcsD $(2)/libtaajui.a.new $(2)/taajui/taajui.o && { $(call replace-if-changed,$(2)/libtaajui.a); }
	@! $(LLVM_NM) -g --defined-only $(2)/libtaajui.a | grep -v -e '^$$' -e ':$$' -e ' taaj_ui_' || { echo "FAIL: libtaajui.a exports more than taaj_ui_* (TAAJUI_PRIVATE)" >&2; exit 1; }
endef
.PHONY: taajui64 taajui-aarch64
taajui64: libc64
ifeq ($(HAVE_CC),yes)
	@echo "Building libtaajui..."
	cd $(TAAJUI_DIR) && $(USER_CARGO) build --release
	$(call taajui-archive,$(TAAJUI_DIR)/target/$(USER_TARGET)/release/libtaajui.a,$(C_BIN))
	@echo "  CC      $(NOTES_C)"
	@clang $(TAAJ_CFLAGS) -c $(NOTES_C) -o $(C_BIN)/notes.o
	@ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/notes.o $(TAAJUI_LDLIBS) -o $(C_BIN)/notes
	@# The C applications tools/new-app.py made (C_APP_PROGRAMS), as notes.
	@for app in $(C_APP_PROGRAMS); do \
	    echo "  CC      $(TAAJUI_DIR)/c/$$app.c"; \
	    clang $(TAAJ_CFLAGS) -c $(TAAJUI_DIR)/c/$$app.c -o $(C_BIN)/$$app.o \
	        && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/$$app.o $(TAAJUI_LDLIBS) -o $(C_BIN)/$$app || exit 1; \
	done
else
	@echo "Clang or lld not found: no libtaajui (sudo apt install clang lld)"
endif
# The notes package (k275-capi-1): only its menu entry, apps/notes.entry
# (k275-menu-1's /system/apps) - the program itself goes in /bin, where
# the shell starts it by name (a package's /system/bin is not, yet: J99).
# notes-package DIR: DIR/notes-VERSION.pkg.
define notes-package
	@$(PKGTOOL) pack $(1)/notes-$(PACKAGE_VERSION).pkg --key $(SIGNING_KEY).seed --name notes --version $(PACKAGE_VERSION) \
	    --summary "notes, libtaajui's demo: its menu entry" --dir apps --file apps/notes.entry=$(TAAJUI_DIR)/apps/notes.entry > /dev/null
endef
# libtaajui.so.1 (k275-chooser-1): the toolkit as a shared library, on
# k216-shared-7's pattern - the same crate built position-independent,
# linked against libc.so, only taaj_ui_* exported, its SONAME the
# interface's major version (minor versions only add); and notes linked
# with it, in C_BIN/dynamic (tools/build-taajui-so.sh says how). The
# taajui package puts it at /system/lib, where imaged links it ahead of
# time with a program that names it; it needs libc (libc.so). Its header
# is libc-dev's (include/taaj/ui.h: one owner per file).
TAAJUI_SONAME = libtaajui.so.$(shell sed -n 's/^\#define TAAJ_UI_VERSION_MAJOR \([0-9][0-9]*\).*/\1/p' $(LIBC_DIR)/include/taaj/ui.h)
.PHONY: taajui-shared64 taajui-shared-aarch64 taajui-package64 taajui-package-aarch64
taajui-shared64: libc-shared64 taajui64
ifeq ($(HAVE_CC),yes)
	@LLVM_OBJCOPY=$(LLVM_OBJCOPY) LLVM_NM=$(LLVM_NM) tools/build-taajui-so.sh x86_64 $(C_BIN) "$(TAAJ_CFLAGS)"
endif
taajui-shared-aarch64: libc-shared-aarch64 taajui-aarch64
ifeq ($(HAVE_CC),yes)
	@USER_A64_TARGET=$(USER_A64_TARGET) LLVM_OBJCOPY=$(LLVM_OBJCOPY) LLVM_NM=$(LLVM_NM) tools/build-taajui-so.sh aarch64 $(C_A64_BIN) "$(TAAJ_A64_CFLAGS)"
endif
# taajui-package DIR: DIR/taajui-VERSION.pkg, from DIR's libtaajui.so build.
define taajui-package
	@[ -f $(1)/$(TAAJUI_SONAME) ] || { echo "FAIL: no $(1)/$(TAAJUI_SONAME) (make taajui-shared64 or taajui-shared-aarch64)" >&2; exit 1; }
	@$(PKGTOOL) pack $(1)/taajui-$(PACKAGE_VERSION).pkg --key $(SIGNING_KEY).seed --name taajui --version $(PACKAGE_VERSION) \
	    --summary "libtaajui, the window toolkit for C programs, as a shared library" --needs libc --dir lib \
	    --file lib/$(TAAJUI_SONAME)=$(1)/$(TAAJUI_SONAME) > /dev/null
endef
taajui-package64: taajui-shared64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call taajui-package,$(C_BIN))
endif
taajui-package-aarch64: taajui-shared-aarch64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call taajui-package,$(C_A64_BIN))
endif
# put-notes DISK FILE: notes in DISK's /bin, signed with the disk's
# other programs (sign-disk-for) - its manifest, user/manifests/
# notes.manifest, gives it "windows" - and the notes package (its menu
# entry) in use there, signed by the build's key, which test disks
# trust: gui-test.sh starts notes from the panel menu.
define put-notes
	$(call sign-disk-for,$(1),notes=$(2))
	@$(TFSTOOL_RS) put $(1) bin/notes $(2) > /dev/null
	$(call notes-package,$(dir $(2)))
	$(call put-store-package,$(1),$(dir $(2))notes-$(PACKAGE_VERSION).pkg,notes)
endef

# make: pdpmake, a public-domain POSIX make (ports/pdpmake, journal
# entry 078), built as the C programs are, as build/c/make. On TheTaaJ:
#   with programs make        (it starts each command: posix_spawn)
# Two of its comparisons are of int and size_t, upstream: not warned.
PDPMAKE_PARTS = check input macro main make modtime rules target utils
pdpmake64: cprogs64
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(C_BIN)/pdpmake
	@for part in $(PDPMAKE_PARTS); do \
	    echo "  CC      ports/pdpmake/$$part.c"; \
	    clang $(TAAJ_CFLAGS) -Wno-sign-compare -c ports/pdpmake/$$part.c -o $(C_BIN)/pdpmake/$$part.o || exit 1; \
	done
	@ld.lld $(TAAJ_LDFLAGS) $(addprefix $(C_BIN)/pdpmake/,$(addsuffix .o,$(PDPMAKE_PARTS))) $(LIBC_A) -o $(C_BIN)/make
endif

# Features for the kernel every target builds: `make
# KERNEL64_FEATURES=separate-tables boot64-test` boots with separate
# tables for programs (K94) on a CPU that does not need them. The AArch64
# kernel too (kernel-aarch64, and aarch64-test.sh's own builds): `make
# KERNEL64_FEATURES=separate-tables aarch64-test` (k94-a64-1).
KERNEL64_FEATURES ?=
kernel64: user64
	@echo "Building the 64-bit kernel..."
	cd $(KERNEL64_DIR) && cargo build --release $(if $(KERNEL64_FEATURES),--features $(KERNEL64_FEATURES))
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL64_DIR)/target/x86_64-unknown-none/release/kernel64

# The kernel's signature (K107): TheTaaJBoot checks every kernel it
# boots with the public key built into it; tools/kernel-sign.c signs
# them. The key pair is made once in the build directory - never in the
# repository, which is public - unless KERNEL_KEY names another: a real
# installation keeps its own, somewhere safe. Its public half goes into
# the loader as kernel-key.h. (`make clean` makes a new pair: a disk
# installed before then has kernels the new loader will not take under
# Secure Boot.)
KERNEL_KEY      ?= $(BUILD_DIR)/keys/kernel.key
KERNEL_KEY_DIR   = $(BUILD_DIR)/keys
KERNEL_SIGN      = $(BUILD_DIR)/tools/kernel-sign
MONOCYPHER_DIR   = ports/monocypher/src
$(KERNEL_SIGN): tools/kernel-sign.c $(MONOCYPHER_DIR)/monocypher.c $(MONOCYPHER_DIR)/optional/monocypher-ed25519.c
	@mkdir -p $(dir $@)
	$(HOST_CC) -O2 -Wall -Wextra -I$(MONOCYPHER_DIR) -I$(MONOCYPHER_DIR)/optional -o $@ $^
# Always run (cheap): it makes the key if there is none, and rewrites the
# header only when the key changed - so the loader is rebuilt then only.
kernel-key: $(KERNEL_SIGN)
	@mkdir -p $(KERNEL_KEY_DIR) $(dir $(KERNEL_KEY))
	@$(KERNEL_SIGN) keygen $(KERNEL_KEY)
	@$(KERNEL_SIGN) header $(KERNEL_KEY) $(KERNEL_KEY_DIR)/kernel-key.h

uefi-loader: kernel-key
ifeq ($(HAVE_CLANG),yes)
	@echo "Building the UEFI loader..."
	$(MAKE) -C $(UEFI_DIR) ROOT_DIR=$(abspath bootloader) MONOCYPHER=$(abspath $(MONOCYPHER_DIR)) KEY_HEADER_DIR=$(abspath $(KERNEL_KEY_DIR))
else
	@echo "NOTE: clang/lld-link not found - skipping the UEFI loader (sudo apt install clang lld)"
endif

# One ISO that boots both ways. El Torito, the CD boot standard, allows
# several boot entries: BIOS firmware takes the first (stage1.bin), UEFI
# firmware the one marked EFI - a small FAT image holding the loader as
# EFI/BOOT/BOOTX64.EFI (the path firmware looks for when nothing else is
# configured) and its own copy of the kernel.
#
# The kernel is a copy without debug info: stage2 reads the whole file
# through a 1 MiB staging window, and the symbols stay in the original.
#
# The ISO is also a disk image (a "hybrid"): written to a USB stick, it
# boots from it. Its first sector is a master boot record (mbr.bin, the
# bootloader's), whose partition table mkiso fills in: partition 1 the
# ISO 9660 file system (from 32 KiB on, with descriptors of its own),
# marked active for the BIOS; partition 2 the same FAT image the UEFI El
# Torito entry has, typed 0xEF - the EFI system partition UEFI firmware
# looks for on a disk. hybrid64 OUT EXTRA: EXTRA, more mkiso options (the
# stick's TaajFS partition). mkiso is TheTaaJ's own (J24, tools/mkiso):
# xorriso is no longer needed to make an image.
HYBRID64_OPTIONS = --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img --append 2 0xef $(ESP64_IMG)
define hybrid64
	$(MKISO) $(HYBRID64_OPTIONS) $(2) -o $(1) $(ISO64_DIR)
endef

# The EFI partitions' contents: the directories (mmd), then the files
# (mcopy), as FILE=PATH - one list for make's recipes (iso64,
# aarch64-esp) and for the script TheTaaJ makes them by (selfbuild-6,
# selfbuild-image-scripts). esp-files IMAGE FILE=PATH...
ESP_LABEL     = TAAJESP
ESP_DIRS      = EFI EFI/BOOT kernel
ESP64_KIB     = 32768
ESP64_FILES   = $(UEFI_EFI)=EFI/BOOT/BOOTX64.EFI $(ISO64_DIR)/kernel/kernel.elf=kernel/kernel.elf $(KERNEL64_SIG)=kernel/kernel.elf.sig
# 48 MiB since stack-batch-2: the AArch64 Image, which carries the
# programs, passed 16 MiB (16792801 bytes), and crashrec-test's second
# kernel and netdebug-test's gdb-stub kernel (16813281) no longer fit
# beside it in 32 MiB: mtools' "Disk full" (its full test, 2026-12-30).
A64_ESP_KIB   = 49152
A64_ESP_FILES = $(UEFI_A64_EFI)=EFI/BOOT/BOOTAA64.EFI $(KERNEL_A64_IMAGE)=kernel/Image $(KERNEL_A64_IMAGE).sig=kernel/Image.sig
define esp-files
	TZ=UTC0 mmd -i $(1) $(addprefix ::/,$(ESP_DIRS))
	$(foreach f,$(2),TZ=UTC0 mcopy -i $(1) $(word 1,$(subst =, ,$(f))) ::/$(word 2,$(subst =, ,$(f)))
	)
endef

iso64: build-bootloader kernel64 uefi-loader mkiso
	@echo "Creating the 64-bit ISO image..."
	rm -rf $(ISO64_DIR)
	mkdir -p $(ISO64_DIR)/kernel
	cp $(STAGE1_BIN) $(STAGE2_BIN) $(ISO64_DIR)/
	$(KERNEL_STRIP) $(KERNEL64_ELF) $(ISO64_DIR)/kernel/kernel.elf
	$(KERNEL_SIGN) sign $(KERNEL_KEY) $(ISO64_DIR)/kernel/kernel.elf
	mv $(ISO64_DIR)/kernel/kernel.elf.sig $(KERNEL64_SIG)
ifeq ($(HAVE_CLANG),yes)
# The ESP's size: the kernel, with the programs
# it carries, outgrew 4 (4.1 MB with the NIC rings, K54: "Disk full";
# 4.2 MB once swapd sealed its pages with the audited library, K183; and
# past 4 MiB when the programs became position-independent, K25), and was
# 7.1 MB of 8 at night-b4, 8.7 MB at night-b19 (TheJat-WSL, 2026-12-12).
# 32 MiB, as AArch64's, since stack-night-1 (2026-12-26): the stripped
# kernel was 16,799,960 bytes with groups 4-7 and the g6/g7 dry runs
# stacked - "Disk full" in iso64 at 16 MiB.
# El Torito counts the image in 512-byte sectors, 16 bits: 32 MiB at most.
	$(MKFS_FAT) -C -n $(ESP_LABEL) $(ESP64_IMG) $(ESP64_KIB) >/dev/null
	$(call esp-files,$(ESP64_IMG),$(ESP64_FILES))
	$(call hybrid64,$(ISO64_IMG),)
else
	$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -o $(ISO64_IMG) $(ISO64_DIR)
endif

# The boot menu for use (K259 step 2, boot-11; the user, 2026-12-18:
# "yes, make selftest=quick the default for ordinary boots"): the quick
# self-tests first. Only what a person boots gets it - make run64's and
# run64-uefi's CD (run-iso64), the stick (stick64), and the /boot that a
# run disk or stick carries for `install` (run-disk with RUN_DISK_BOOT=
# yes), so an installed system boots quick too. Every test image stays
# without a menu: the loaders then boot with no command line and every
# self-test runs, exactly as before (no test script changes).
#   - "default", not \kernel\kernel.elf: A/B's kernel (K132) - a path
#     would bypass it, and an installed system would never try a new one.
#   - timeout 0: no wait, the point of K259. A 2 or 3 pressed while the
#     machine starts is still read first, by both loaders (the UEFI menu's
#     first ReadKeyStroke, the BIOS menu's Key with no ticks left).
#   - Recovery keeps every self-test: it is for a machine that is not well.
# use-menu FILE writes it.
define use-menu
	@printf '%s\n' '# The boot for use (K259, boot-11): the quick self-tests.' \
	    '# 2 or 3 pressed as the machine starts: every self-test, or recovery.' \
	    'timeout 0' \
	    'entry TheTaaJ | default | selftest=quick' \
	    'entry TheTaaJ, every self-test | default |' \
	    'entry Recovery, every self-test | default | recovery' > $(1)
endef

# The CD make run64 and run64-uefi boot (boot-11): the tests' ISO copied,
# with use-menu's menu.cfg where each loader reads it - the ESP's
# \kernel\menu.cfg (UEFI) and the ISO 9660 tree's KERNEL/MENU.CFG (the
# BIOS loader, once k133-bios-1 is in: before it, the BIOS loader reads
# no menu and boots with every self-test, as it always did). The tests'
# own ISO (ISO64_IMG) is not touched.
RUN64_DIR = $(BUILD_DIR)/run64
RUN64_IMG = $(RUN64_DIR)/run64.iso
# `make run64 RUN_SELFTEST=full` (or run64-uefi): the tests' own CD, with
# no menu - every self-test, as every boot had before boot-11. The
# testing notes' steps that read a `[selftest]` line after make run64 need
# it (or 2 pressed as the machine starts).
RUN_SELFTEST ?= quick
RUN64_CD = $(if $(filter full,$(RUN_SELFTEST)),$(ISO64_IMG),$(RUN64_IMG))
.PHONY: run-iso64
run-iso64: iso64
	@rm -rf $(RUN64_DIR) && mkdir -p $(RUN64_DIR) && cp -r $(ISO64_DIR) $(RUN64_DIR)/iso
	$(call use-menu,$(RUN64_DIR)/iso/kernel/menu.cfg)
ifeq ($(HAVE_CLANG),yes)
	@TZ=UTC0 mcopy -o -i $(RUN64_DIR)/iso/efiboot.img $(RUN64_DIR)/iso/kernel/menu.cfg ::/kernel/menu.cfg
	@$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img --append 2 0xef $(RUN64_DIR)/iso/efiboot.img -o $(RUN64_IMG) $(RUN64_DIR)/iso > /dev/null
else
	@$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -o $(RUN64_IMG) $(RUN64_DIR)/iso > /dev/null
endif

# A USB stick to boot from and keep files on: the hybrid ISO, and after
# it a third partition (type 0x7F, "for experimental operating
# systems") holding a TaajFS volume - fs finds it there. STICK_DISK is
# that volume, made and kept up to date as the run disk is:
#   make stick64
#   sudo dd if=build/stick64.img of=/dev/sdX bs=4M conv=fsync
# (sdX: the stick - everything on it is lost.) Or in QEMU, booted from
# a USB stick with no CD: make run64-stick (BIOS), run64-stick-uefi.
STICK64_IMG = $(BUILD_DIR)/stick64.img
STICK_DISK ?= $(BUILD_DIR)/stick-disk.img
stick64: run-iso64
ifneq ($(HAVE_CLANG),yes)
	@echo "ERROR: no UEFI loader - it needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@$(MAKE) --no-print-directory run-disk RUN_DISK=$(STICK_DISK) RUN_DISK_BOOT=yes
	@# The run CD's tree and ESP, with the menu for use (boot-11) - hybrid64 as the tests' image is, from run-iso64's copy.
	$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img \
		--append 2 0xef $(RUN64_DIR)/iso/efiboot.img --append 3 0x7f $(STICK_DISK) -o $(STICK64_IMG) $(RUN64_DIR)/iso
	@echo "Made $(STICK64_IMG): write it to a USB stick (see the Makefile) or boot it with make run64-stick"

# How many CPUs `make run64` gives the machine: `make run64 RUN_CPUS=1`.
RUN_CPUS ?= 4
# `make run64 TAAJ_CPU=max`: a CPU model with PCIDs (K71), as the tests take it.

# How much memory `make run64` and `make run-aarch64` give it: `make
# run64 RUN_MEMORY=4G` for programs that want a lot (bigmem big).
RUN_MEMORY ?= 512M

# KVM when /dev/kvm can be opened, else QEMU emulates: `make run64
# RUN_ACCEL=tcg` to emulate anyway. TAAJ_ACCEL (worked out at the top,
# and read by the test scripts) sets it too.
RUN_ACCEL ?= $(TAAJ_ACCEL)

# The host's GPU for the guest (K229, k229-virgl-1, step 0): virtio-gpu's
# 3D device (virtio-gpu-gl-pci), whose commands QEMU's virglrenderer
# runs on the host's OpenGL. QEMU needs a display that has OpenGL for
# it: egl-headless (the tests: no window) renders through a DRM render
# node, /dev/dri/renderD*; gtk,gl=on (make run64) through the desktop's.
#   TAAJ_GPU=auto  (the default) the GPU boots (virgl64-test) run where
#                  a render node can be opened and QEMU has the device;
#                  elsewhere they are skipped, and say so. make run64
#                  stays as it was: its window has no OpenGL to ask for.
#   TAAJ_GPU=yes   they run, and fail if the host cannot; make run64
#                  gives the guest the 3D device, in a window with GL.
#   TAAJ_GPU=no    never.
# Which GL draws on the host: on WSL2 (/dev/dxg), Mesa's d3d12 driver -
# the Windows GPU - not llvmpipe, Mesa's choice for a render node that
# belongs to no GPU driver (WSL2's is vgem's, a dummy: `sudo modprobe
# vgem` once a boot makes it). TAAJ_GPU_DRIVER=llvmpipe draws on the
# CPU anyway. TAAJ_GPU_ADAPTER picks the Windows GPU by a piece of its
# name (`make virgl64-test TAAJ_GPU_ADAPTER=NVIDIA`): d3d12 takes
# Windows' first, often the integrated one. The journal of k229-virgl-1
# measured both (docs/gl.md).
TAAJ_GPU ?= auto
TAAJ_GPU_NODE = $(shell for node in /dev/dri/renderD*; do [ -r "$$node" ] && [ -w "$$node" ] && { echo "$$node"; break; }; done)
TAAJ_GPU_QEMU = $(shell qemu-system-x86_64 -device help 2>/dev/null | grep -q '"virtio-gpu-gl-pci"' && echo yes)
TAAJ_GPU_ON = $(if $(filter yes,$(TAAJ_GPU)),yes,$(if $(filter auto,$(TAAJ_GPU)),$(if $(TAAJ_GPU_NODE),$(TAAJ_GPU_QEMU))))
TAAJ_GPU_DRIVER ?= $(if $(wildcard /dev/dxg),d3d12)
TAAJ_GPU_ADAPTER ?=
TAAJ_GPU_ENV = $(if $(TAAJ_GPU_DRIVER),GALLIUM_DRIVER=$(TAAJ_GPU_DRIVER)) $(if $(TAAJ_GPU_ADAPTER),MESA_D3D12_DEFAULT_ADAPTER_NAME=$(TAAJ_GPU_ADAPTER))
# The device alone (-vga none: the guest's screen is the GPU's, as in
# screen-test's virtio boot), and the tests' display.
TAAJ_GPU_DEVICE = -vga none -device virtio-gpu-gl-pci
TAAJ_GPU_HEADLESS = -display egl-headless$(if $(TAAJ_GPU_NODE),$(screen_comma)rendernode=$(TAAJ_GPU_NODE))
# make run64 TAAJ_GPU=yes: the window QEMU draws the guest's screen in
# with GL (WSLg's d3d12 here). RUN_GPU_DISPLAY=egl-headless for none.
RUN_GPU_DISPLAY ?= gtk,gl=on
RUN_GPU_ARGS = $(if $(filter yes,$(TAAJ_GPU)),$(TAAJ_GPU_DEVICE) -display $(RUN_GPU_DISPLAY))
RUN_GPU_ENV = $(if $(filter yes,$(TAAJ_GPU)),$(TAAJ_GPU_ENV))

run64: run-iso64 run-disk
	$(RUN_GPU_ENV) qemu-system-x86_64 -accel $(RUN_ACCEL) -m $(RUN_MEMORY) -smp $(RUN_CPUS) -cdrom $(RUN64_CD) -boot d -serial stdio $(RUN_DISK_ARGS) $(RUN_NET) $(RUN_USB_ARGS) $(RUN_SCREEN_ARGS) $(RUN_SOUND_ARGS) $(RUN_GPU_ARGS) $(if $(TAAJ_CPU),-cpu $(TAAJ_CPU))

# What the host gives TAAJ_GPU, without a guest (k229-virgl-1, step 0):
# QEMU started with the 3D device and egl-headless, and which GL it
# loaded - d3d12 with the Windows GPU's driver, or llvmpipe.
.PHONY: gpu-host-check
gpu-host-check:
	@TAAJ_GPU_NODE="$(TAAJ_GPU_NODE)" TAAJ_GPU_QEMU="$(TAAJ_GPU_QEMU)" TAAJ_GPU_ENV="$(TAAJ_GPU_ENV)" sh tools/gpu-host-check.sh

run64-uefi: run-iso64 run-disk
ifneq ($(HAVE_CLANG),yes)
	@echo "ERROR: no UEFI loader in the ISO - it needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	qemu-system-x86_64 -accel $(RUN_ACCEL) -m $(RUN_MEMORY) -smp $(RUN_CPUS) -bios $(OVMF) -cdrom $(RUN64_CD) -boot d -serial stdio $(RUN_DISK_ARGS) $(RUN_NET) $(RUN_USB_ARGS) $(RUN_SCREEN_ARGS) $(RUN_SOUND_ARGS)

# Booted from the USB stick (make stick64), with no CD and no other
# disk: a USB keyboard and mouse beside it. The files written land in
# build/stick64.img.
# A screen of another size (K124): `make run64 RUN_SCREEN=2560x1600` -
# QEMU's screen says it is that big (its EDID); the loader takes that
# size, and a screen of 2560x1440 or more is scaled.
RUN_SCREEN ?=
screen_comma := ,
RUN_SCREEN_ARGS = $(if $(RUN_SCREEN),-vga none -device VGA$(screen_comma)edid=on$(screen_comma)xres=$(word 1,$(subst x, ,$(RUN_SCREEN)))$(screen_comma)yres=$(word 2,$(subst x, ,$(RUN_SCREEN)))$(screen_comma)vgamem_mb=64)
# A sound card to hear (K47, K127's screen reader): `make run64
# RUN_SOUND=pa` - QEMU's audio driver for the host's speakers (pa for
# PulseAudio, which WSLg has; alsa, pipewire, coreaudio, dsound). None
# unless asked for: a machine with no sound would not start.
RUN_SOUND ?=
RUN_SOUND_ARGS = $(if $(RUN_SOUND),-audiodev $(RUN_SOUND)$(screen_comma)id=snd0 -device intel-hda -device hda-output$(screen_comma)audiodev=snd0)
RUN_STICK_ARGS = -device qemu-xhci,id=xhci -drive file=$(STICK64_IMG),format=raw,if=none,id=stick \
	-device usb-storage,bus=xhci.0,drive=stick,bootindex=0 -device usb-kbd,bus=xhci.0 -device usb-mouse,bus=xhci.0
run64-stick: stick64
	qemu-system-x86_64 -accel $(RUN_ACCEL) -m $(RUN_MEMORY) -smp $(RUN_CPUS) -serial stdio $(RUN_STICK_ARGS) $(RUN_NET)

run64-stick-uefi: stick64
	qemu-system-x86_64 -accel $(RUN_ACCEL) -m $(RUN_MEMORY) -smp $(RUN_CPUS) -bios $(OVMF) -serial stdio $(RUN_STICK_ARGS) $(RUN_NET)

# The PC of the tests by hand (docs/milestones/M1-manual-test.md): TheTaaJ's
# stick, an empty internal disk, and a hub with four people's sticks
# (tools/handtest/pc.sh). `make pc64` builds it all anew, in build/pc/;
# `make run64-pc` starts it and builds nothing, so what was written stays;
# `make run64-pc PC_STICK=no` starts it with TheTaaJ's stick pulled out.
# PC_ARGS: more of QEMU's arguments.
PC_DIR = $(BUILD_DIR)/pc
PC_STICK ?= yes
.PHONY: pc64 run64-pc handtest64-test
pc64: stick64
	@OVMF=$(OVMF) tools/handtest/pc.sh new $(PC_DIR)
	@cp --sparse=always $(STICK64_IMG) $(PC_DIR)/stick.img
	@echo "Made the PC in $(PC_DIR): start it with make run64-pc"

run64-pc:
	@args=$$(OVMF=$(OVMF) tools/handtest/pc.sh args $(PC_DIR) $(if $(filter no,$(PC_STICK)),no,$(PC_DIR)/stick.img)) || exit 1; \
	    exec qemu-system-x86_64 -accel $(RUN_ACCEL) -m $(RUN_MEMORY) -smp $(RUN_CPUS) -serial stdio $$args -netdev user,id=n0 -device e1000e,netdev=n0 $(PC_ARGS)

# The steps of those tests, typed on that PC.
HANDTEST64_LOG = $(BUILD_DIR)/handtest-64
handtest64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the installed disk boots with the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(HANDTEST64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS))
	$(call put-boot,$(HANDTEST64_LOG).disk)
	$(call hybrid64,$(HANDTEST64_LOG).img,--append 3 0x7f $(HANDTEST64_LOG).disk)
	@OVMF=$(OVMF) tools/handtest/pc-test.sh $(HANDTEST64_LOG).img $(HANDTEST64_LOG)
	@echo "handtest64-test passed"

# A boot for use (K259): the same kernel given selftest=quick by a
# menu.cfg with no wait, on a copy of the ISO (as uefi-menu-test makes
# its own - the tests' ISO has no menu), as DIR/quick.iso. Hybrid as the
# tests' image is (hybrid64), so that it boots from a disk too, as an
# installed system does (boot-9: it was a CD image only, and QEMU's CD
# drive reads the kernel ten times slower than a disk).
define quick-iso64
	@rm -rf $(1) && mkdir -p $(1)/iso && cp -r $(ISO64_DIR)/. $(1)/iso/
	@printf '# a boot for use\ntimeout 0\nentry TheTaaJ | \\kernel\\kernel.elf | selftest=quick\n' > $(1)/menu.cfg
	@TZ=UTC0 mcopy -o -i $(1)/iso/efiboot.img $(1)/menu.cfg ::/kernel/menu.cfg
	@$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img --append 2 0xef $(1)/iso/efiboot.img -o $(1)/quick.iso $(1)/iso > /dev/null
endef

# The boot for use, checked (K259, boot-9): quick-iso64's image booted
# by UEFI from a disk to the shell, its quick timer check passed, and
# the timer's rate taken as boot-9 says - stated and believed with no
# PIT, or measured by the PIT when nothing states it (TCG).
QUICKBOOT64_LOG = $(BUILD_DIR)/quickboot64.log
QUICKBOOT64_DIR = $(BUILD_DIR)/quickboot64
.PHONY: quickboot64-test
quickboot64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(QUICKBOOT64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS))
	$(call quick-iso64,$(QUICKBOOT64_DIR))
	@$(KERNEL64_DIR)/scripts/quickboot-test.sh $(QUICKBOOT64_DIR)/quick.iso $(QUICKBOOT64_LOG).disk $(QUICKBOOT64_LOG) $(TAAJ_ACCEL)
	@rm -rf $(QUICKBOOT64_DIR)
	@echo "quickboot64-test passed"

# A PC CPU switched off and started again under load (K256,
# k256-offline-1): the tests' kernel given `cpuoff=cycle` by a menu with
# no wait, on a copy of the ISO as quick-iso64 makes one, booted by UEFI
# on a q35 with four CPUs, NVMe and virtio-net - CPU 1 switched off
# (INIT) and on (STARTUP) three times while the shell pings and reads
# and writes the disk; every interrupt kept (scripts/cpuoff-test.sh).
# Three times: the interrupts moved in the devices' MSI-X entries, and
# with QEMU's VT-d or AMD-Vi remapping them (intremap=on) in its entries. Then booted
# by the BIOS, whose menu (the ISO tree's) says `cpuoff=sleep`: CPU 1
# switched off, a suspend to RAM, and CPU 1 still off after the wake,
# then started again.
CPUOFF64_LOG = $(BUILD_DIR)/cpuoff64.log
CPUOFF64_DIR = $(BUILD_DIR)/cpuoff64
.PHONY: cpuoff64-test
cpuoff64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the q35 boot needs the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(CPUOFF64_LOG).disk)
	@rm -rf $(CPUOFF64_DIR) && mkdir -p $(CPUOFF64_DIR)/iso && cp -r $(ISO64_DIR)/. $(CPUOFF64_DIR)/iso/
	@printf '# cpuoff64-test\ntimeout 0\nentry TheTaaJ | \\kernel\\kernel.elf | cpuoff=cycle\n' > $(CPUOFF64_DIR)/menu.cfg
	@printf '# cpuoff64-test, the BIOS boot\ntimeout 0\nentry TheTaaJ | \\kernel\\kernel.elf | cpuoff=sleep\n' > $(CPUOFF64_DIR)/iso/kernel/menu.cfg
	@TZ=UTC0 mcopy -o -i $(CPUOFF64_DIR)/iso/efiboot.img $(CPUOFF64_DIR)/menu.cfg ::/kernel/menu.cfg
	@$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img --append 2 0xef $(CPUOFF64_DIR)/iso/efiboot.img -o $(CPUOFF64_DIR)/cpuoff.iso $(CPUOFF64_DIR)/iso > /dev/null
	@OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/cpuoff-test.sh $(CPUOFF64_DIR)/cpuoff.iso $(CPUOFF64_LOG).disk $(CPUOFF64_LOG)
	@IOMMU=intel OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/cpuoff-test.sh $(CPUOFF64_DIR)/cpuoff.iso $(CPUOFF64_LOG).disk $(CPUOFF64_LOG).iommu
	@IOMMU=amd OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/cpuoff-test.sh $(CPUOFF64_DIR)/cpuoff.iso $(CPUOFF64_LOG).disk $(CPUOFF64_LOG).amd
	@MODE=sleep OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/cpuoff-test.sh $(CPUOFF64_DIR)/cpuoff.iso $(CPUOFF64_LOG).disk $(CPUOFF64_LOG).sleep
	@rm -rf $(CPUOFF64_DIR)
	@echo "cpuoff64-test passed"

# What a page's first touch costs (fault-cost-1): `memuser touch`, three
# times, under KVM where there is one - 4 KiB pages, after a discard,
# read then written, and 2 MiB big pages (K91). A measurement, not a
# test: nothing is checked, so it is not in test64.
FAULT_BENCH64_LOG = $(BUILD_DIR)/fault-bench64.log
.PHONY: fault-bench64
fault-bench64: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(FAULT_BENCH64_LOG).disk)
	@TAAJ_ACCEL=$(TAAJ_ACCEL) $(KERNEL64_DIR)/scripts/fault-bench.sh $(ISO64_IMG) $(FAULT_BENCH64_LOG).disk $(FAULT_BENCH64_LOG)

# TheTaaJ against Linux (bench-1, bench/README.md): one C program,
# bench/taajbench.c, built for both, on one QEMU machine - KVM where
# there is one, -cpu host, 2 CPUs, 2 GiB, a virtio disk and card - with
# Alpine Linux's virt ISO (bench/get-linux.sh, downloaded once into
# build/bench-linux). Boots, files, program starts, the network,
# memory, switching, system calls: the table in bench/results/DATE.md.
# A measurement, not a test: not in test64. PERF_LOCK, a lock file the
# host's timed runs share; BENCH_ARGS, run.py's options (--no-wait).
BENCH_DIR       = $(BUILD_DIR)/bench
BENCH_LINUX_DIR = $(BUILD_DIR)/bench-linux
.PHONY: bench64
bench64: iso64 cprogs64 tfstool-rs
	@mkdir -p $(BENCH_DIR)/taaj $(BENCH_DIR)/linux
	clang $(TAAJ_CFLAGS) -c bench/taajbench.c -o $(BENCH_DIR)/taaj/taajbench.o
	ld.lld $(TAAJ_LDFLAGS) $(BENCH_DIR)/taaj/taajbench.o $(LIBC_A) -o $(BENCH_DIR)/taaj/taajbench
	gcc -O2 -Wall -Wextra -Werror -std=c11 -static -pthread bench/taajbench.c -o $(BENCH_DIR)/linux/taajbench
	@# The boot for use (K259): selftest=quick, for BIOS and UEFI.
	@rm -rf $(BENCH_DIR)/quick && mkdir -p $(BENCH_DIR)/quick/iso && cp -r $(ISO64_DIR)/. $(BENCH_DIR)/quick/iso/
	@printf '# a boot for use\ntimeout 0\nentry TheTaaJ | \\kernel\\kernel.elf | selftest=quick\n' > $(BENCH_DIR)/quick/iso/kernel/menu.cfg
	@TZ=UTC0 mcopy -o -i $(BENCH_DIR)/quick/iso/efiboot.img $(BENCH_DIR)/quick/iso/kernel/menu.cfg ::/kernel/menu.cfg
	@$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img --append 2 0xef $(BENCH_DIR)/quick/iso/efiboot.img -o $(BENCH_DIR)/quick.iso $(BENCH_DIR)/quick/iso > /dev/null
	@rm -rf $(BENCH_DIR)/quick
	@TFSTOOL=$(abspath $(TFSTOOL_RS)) PKGTOOL=$(abspath $(PKGTOOL)) PACKAGE_VERSION=$(PACKAGE_VERSION) \
	    bench/make-disks.sh $(BENCH_DIR) $(BENCH_DIR)/taaj/taajbench $(BENCH_DIR)/linux/taajbench
	@PERF_LOCK=$(PERF_LOCK) RUN_ARGS="$(BENCH_ARGS) --accel $(TAAJ_ACCEL)" bench/run.sh $(BENCH_DIR)/work $(ISO64_IMG) $(BENCH_DIR)/quick.iso \
	    $$(bench/get-linux.sh $(BENCH_LINUX_DIR)/iso) $(BENCH_DIR)/taaj-disk.img $(BENCH_DIR)/linux-disk.img

# Where a boot's time goes (K23, K259): the PC's boot to the shell, by
# BIOS and by UEFI, three boots each, every line stamped by the host,
# and the milestones' medians - loader, kernel, self-tests, boot done,
# desktop, services, shell; then UEFI again with selftest=quick, as a
# boot for use would be. A measurement, not a test: nothing is
# checked, so it is not in test64. BOOT_TIMELINE_ARGS adds the tool's
# options (--accel tcg, --runs 5).
.PHONY: boot-timeline
BOOT_TIMELINE_DISK = $(BUILD_DIR)/boot-timeline.disk
BOOT_TIMELINE_DIR  = $(BUILD_DIR)/boot-timeline
boot-timeline: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(BOOT_TIMELINE_DISK),$(BOOT_TEST_DISK_BLOCKS))
	python3 tools/boot-timeline.py $(ISO64_IMG) --disk $(BOOT_TIMELINE_DISK) --runs 3 --quiet $(BOOT_TIMELINE_ARGS)
	python3 tools/boot-timeline.py $(ISO64_IMG) --disk $(BOOT_TIMELINE_DISK) --runs 3 --quiet --uefi $(BOOT_TIMELINE_ARGS)
	@# And a boot for use (K259): quick-iso64's image.
	$(call quick-iso64,$(BOOT_TIMELINE_DIR))
	python3 tools/boot-timeline.py $(BOOT_TIMELINE_DIR)/quick.iso --disk $(BOOT_TIMELINE_DISK) --runs 3 --quiet --uefi $(BOOT_TIMELINE_ARGS)

# Boots the 64-bit kernel headless and checks what it printed. A start on
# the "boot every architecture on every commit" rule from the roadmap.
# The x86_64 boot tests type the cprimes limit for this machine's
# accelerator (CPRIMES_LIMIT_X86, above); AArch64's keeps CPRIMES_LIMIT_TCG.
boot64-test boot64-uefi-test intremap64-test: CPRIMES_LIMIT = $(CPRIMES_LIMIT_X86)
boot64-test: iso64 cprogs64 tfstool-rs | smp64-test
	@echo "Booting the 64-bit kernel headless via BIOS (serial log: $(SERIAL64_LOG))..."
	$(call make-test-disk,$(SERIAL64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS))
	@# A removal held as unlink's is however little is free (fs-meta-1):
	@# survive's is then made again from the intent log after the file
	@# service's crash - the one boot that does, as no test disk has the
	@# 64 MiB free a held removal otherwise needs.
	@printf 'test\n' > $(SERIAL64_LOG).disk.hold && $(TFSTOOL_RS) put $(SERIAL64_LOG).disk etc/fs-hold-removes $(SERIAL64_LOG).disk.hold > /dev/null && rm -f $(SERIAL64_LOG).disk.hold
	@DISK=$(SERIAL64_LOG).disk KEYS="$(TEST_KEYS)" $(KERNEL64_DIR)/scripts/qemu-boot.sh $(ISO64_IMG) $(SERIAL64_LOG)
	@DISK=$(SERIAL64_LOG).disk TFSTOOL=$(TFSTOOL_RS) CWORDS_HOST=$(CWORDS_HOST) CWORDS_TAAJ=$(C_BIN)/cwords CPRIMES_HOST=$(CPRIMES_HOST) CPRIMES_LIMIT=$(CPRIMES_LIMIT) TYPED="$(TEST_TYPED)" EXPECT="$(TEST_EXPECT);$(EXPECT_HELD_REMOVE)" SCREEN_MAX_INK=700 CHECK_REFINE=1 \
	    $(KERNEL64_DIR)/scripts/check-boot.sh $(SERIAL64_LOG) BIOS
	@echo "boot64-test passed"

# The disk on a SATA controller: an AHCI one added to the PC (BIOS), and
# the q35's own (UEFI), both booted at once (scripts/ahci-test.sh).
AHCI64_LOG = $(BUILD_DIR)/ahci64.log
ahci64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the q35 boot needs the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(AHCI64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/ahci-test.sh $(ISO64_IMG) $(AHCI64_LOG).disk $(AHCI64_LOG)
	@echo "ahci64-test passed"

# The disk on an NVMe controller: a PC (BIOS) with one added, and a q35
# (UEFI) with one that moves at most 16 KiB a command, both booted at
# once (scripts/nvme-test.sh).
NVME64_LOG = $(BUILD_DIR)/nvme64.log
nvme64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the q35 boot needs the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(NVME64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/nvme-test.sh $(ISO64_IMG) $(NVME64_LOG).disk $(NVME64_LOG)
	@echo "nvme64-test passed"

# The system's disk on an SD card in an SD card reader (K220): QEMU's
# sdhci-pci and a 16 MiB sd-card - a power of two, as QEMU wants - so
# the test disk is 4096 blocks (scripts/sdhci-test.sh).
SDHCI64_LOG = $(BUILD_DIR)/sdhci64.log
sdhci64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SDHCI64_LOG).disk,$(TEST_DISK_BLOCKS))
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/sdhci-test.sh $(ISO64_IMG) $(SDHCI64_LOG).disk $(SDHCI64_LOG)
	@echo "sdhci64-test passed"

# The IOMMU (K27) and DMA into a program's own memory (K80): a q35 with
# QEMU's VT-d, the disk on NVMe through it, and QEMU's edu device, whose
# driver checks what a device may and may not reach
# (scripts/iommu-test.sh). At once, the same on an SD card (sdhci-k80-1:
# its ADMA2 told the clients' memory), on a 16 MiB disk as sdhci64-test's,
# and on a USB stick (usb-dma-2: usbstorage lends the clients' memory to
# usb, which maps it for the xHCI controller - usb64-test has no IOMMU,
# so only this boot takes that path).
IOMMU64_LOG = $(BUILD_DIR)/iommu64.log
iommu64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the q35 boot needs the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(IOMMU64_LOG).disk)
	$(call make-test-disk,$(IOMMU64_LOG).sd.disk,$(TEST_DISK_BLOCKS))
	$(call make-test-disk,$(IOMMU64_LOG).usb.disk)
	@DISK_ON=sdhci OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/iommu-test.sh $(ISO64_IMG) $(IOMMU64_LOG).sd.disk $(IOMMU64_LOG).sdhci & sd=$$!; \
	DISK_ON=usb OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/iommu-test.sh $(ISO64_IMG) $(IOMMU64_LOG).usb.disk $(IOMMU64_LOG).usb & usb=$$!; \
	OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/iommu-test.sh $(ISO64_IMG) $(IOMMU64_LOG).disk $(IOMMU64_LOG); nvme=$$?; \
	wait $$sd; sd=$$?; wait $$usb; usb=$$?; [ $$sd = 0 ] && [ $$usb = 0 ] && [ $$nvme = 0 ]
	@echo "iommu64-test passed"

# Interrupt remapping (K27) for every interrupt, not only the IOMMU
# test's: the boot test and three CPU counts on a q35 whose VT-d remaps
# interrupts - the I/O APIC's inputs (keyboard, serial) and every
# device's MSI through the unit's table - so that ordinary interrupts
# are shown to still arrive. And none refused.
INTREMAP64_LOG = $(BUILD_DIR)/intremap64.log
INTREMAP64_ARGS = -machine q35,kernel-irqchip=split -device intel-iommu,intremap=on,eim=off -bios $(OVMF)
intremap64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the q35 boot needs the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@echo "Booting the 64-bit kernel on a q35 with interrupt remapping (serial log: $(INTREMAP64_LOG))..."
	$(call make-test-disk,$(INTREMAP64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS))
	@DISK=$(INTREMAP64_LOG).disk QEMU_ARGS="$(INTREMAP64_ARGS)" KEYS="$(TEST_KEYS)" $(KERNEL64_DIR)/scripts/qemu-boot.sh $(ISO64_IMG) $(INTREMAP64_LOG) 30
	@DISK=$(INTREMAP64_LOG).disk TFSTOOL=$(TFSTOOL_RS) CWORDS_HOST=$(CWORDS_HOST) CWORDS_TAAJ=$(C_BIN)/cwords CPRIMES_HOST=$(CPRIMES_HOST) CPRIMES_LIMIT=$(CPRIMES_LIMIT) TYPED="$(TEST_TYPED)" EXPECT="$(TEST_EXPECT)" SCREEN_MAX_INK=700 \
	    $(KERNEL64_DIR)/scripts/check-boot.sh $(INTREMAP64_LOG) UEFI
	@grep -aq '^\[iommu\] interrupt remapping on: ' $(INTREMAP64_LOG) || { echo "FAIL: interrupt remapping was not switched on (log: $(INTREMAP64_LOG))"; exit 1; }
	@! grep -aq '\[iommu\] refused' $(INTREMAP64_LOG) || { echo "FAIL: something was refused (log: $(INTREMAP64_LOG))"; exit 1; }
	@# The disk behind a bridge to conventional PCI (QEMU's pcie-pci-
	@# bridge): its MSI-X carries the bridge's alias, and its entries
	@# check the bus range instead (SVT 10) - the disk must still work.
	@echo "Booting it with the disk behind a PCIe-to-PCI bridge (serial log: $(INTREMAP64_LOG)-bridge.log)..."
	$(call make-test-disk,$(INTREMAP64_LOG)-bridge.disk,$(BOOT_TEST_DISK_BLOCKS))
	@# (The disk in QEMU_ARGS, after the bridge: QEMU wants a bus made
	@# before a device on it, and qemu-boot.sh puts DISK's first.)
	@QEMU_ARGS="$(INTREMAP64_ARGS) -device pcie-pci-bridge,id=pb -drive file=$(INTREMAP64_LOG)-bridge.disk,format=raw,if=none,id=disk0 -device virtio-blk-pci,bus=pb,drive=disk0" \
	    KEYS="$(TEST_KEYS)" $(KERNEL64_DIR)/scripts/qemu-boot.sh $(ISO64_IMG) $(INTREMAP64_LOG)-bridge.log 30
	@DISK=$(INTREMAP64_LOG)-bridge.disk TFSTOOL=$(TFSTOOL_RS) CWORDS_HOST=$(CWORDS_HOST) CWORDS_TAAJ=$(C_BIN)/cwords CPRIMES_HOST=$(CPRIMES_HOST) CPRIMES_LIMIT=$(CPRIMES_LIMIT) TYPED="$(TEST_TYPED)" EXPECT="$(TEST_EXPECT)" SCREEN_MAX_INK=700 \
	    $(KERNEL64_DIR)/scripts/check-boot.sh $(INTREMAP64_LOG)-bridge.log UEFI
	@grep -aEq '^\[iommu\] [0-9a-f:.]+: behind a bridge to conventional PCI - its interrupts from Buses' $(INTREMAP64_LOG)-bridge.log || { echo "FAIL: the disk behind the bridge was not given its alias (log: $(INTREMAP64_LOG)-bridge.log)"; exit 1; }
	@grep -aq '^\[iommu\] interrupt remapping on: ' $(INTREMAP64_LOG)-bridge.log || { echo "FAIL: remapping not on with the bridge"; exit 1; }
	@! grep -aq '\[iommu\] refused' $(INTREMAP64_LOG)-bridge.log || { echo "FAIL: something was refused behind the bridge"; exit 1; }
	@for cpus in 20 2 1; do \
	    echo "Booting it with $$cpus CPU(s) (serial log: $(INTREMAP64_LOG)-$$cpus.log)..."; \
	    SMP=$$cpus QEMU_ARGS="$(INTREMAP64_ARGS)" $(KERNEL64_DIR)/scripts/qemu-boot.sh $(ISO64_IMG) $(INTREMAP64_LOG)-$$cpus.log 40; \
	    SMP=$$cpus SCREEN_MAX_INK=700 $(KERNEL64_DIR)/scripts/check-boot.sh $(INTREMAP64_LOG)-$$cpus.log UEFI > $(INTREMAP64_LOG)-$$cpus.out \
	        || { tail -5 $(INTREMAP64_LOG)-$$cpus.out; echo "FAIL: with $$cpus CPU(s) (all of it in $(INTREMAP64_LOG)-$$cpus.out)"; exit 1; }; \
	    grep -aq '^\[iommu\] interrupt remapping on: ' $(INTREMAP64_LOG)-$$cpus.log || { echo "FAIL: $$cpus CPU(s): remapping not on"; exit 1; }; \
	    ! grep -aq '\[iommu\] refused' $(INTREMAP64_LOG)-$$cpus.log || { echo "FAIL: $$cpus CPU(s): something was refused"; exit 1; }; \
	done
	@echo "intremap64-test passed"

# AMD's IOMMU (K221): the same checks on a q35 with QEMU's AMD-Vi, twice
# at once - the system disk on q35's own SATA controller (ahci), and on
# a virtio disk (blk) - so that every PC disk driver is seen giving its
# controller the clients' memory through an IOMMU (K80's rest).
IOMMU_AMD64_LOG = $(BUILD_DIR)/iommu64-amd.log
iommu64-amd-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the q35 boot needs the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(IOMMU_AMD64_LOG).disk)
	@cp $(IOMMU_AMD64_LOG).disk $(IOMMU_AMD64_LOG).blk.disk
	@IOMMU=amd DISK_ON=blk OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/iommu-test.sh $(ISO64_IMG) $(IOMMU_AMD64_LOG).blk.disk $(IOMMU_AMD64_LOG).blk & blk=$$!; \
	IOMMU=amd DISK_ON=ahci OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/iommu-test.sh $(ISO64_IMG) $(IOMMU_AMD64_LOG).disk $(IOMMU_AMD64_LOG).ahci; ahci=$$?; \
	wait $$blk && [ $$ahci = 0 ]
	@echo "iommu64-amd-test passed"

# The installer (K12) and where an installed system's kernel lives (K134,
# the EFI system partition): a PC booted from the ISO with its test disk
# (and /boot on it) and an empty NVMe disk of 64 MiB; `install` writes a
# GPT, an EFI system partition with the loader and kernel, and TaajFS
# with every file. Then a q35 with UEFI firmware and that disk alone -
# no CD - must boot from it and find the files (scripts/install-test.sh).
INSTALL64_LOG = $(BUILD_DIR)/install64.log
install64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the installed disk boots with the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(INSTALL64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS))
	$(call put-boot,$(INSTALL64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/install-test.sh $(ISO64_IMG) $(INSTALL64_LOG).disk $(INSTALL64_LOG)
	@echo "install64-test passed"

# The installer in a window (K12, installer-gui-1): driven by keys, it
# refuses a wrong confirmation and leaves cancelled disks as they were
# (their SHA-256 before and after), fails part way on a disk whose
# writes fail (QEMU's blkdebug) leaving no table, and installs encrypted
# with a first user and plain after the warning; the encrypted disk
# boots by UEFI and by BIOS to its user's log-in, which unlocks it, the
# plain one to its user's. Screenshots of the steps beside the log
# (scripts/installer-gui-test.sh). The test disk is install64-test's,
# with the installer on it.
INSTALLERGUI64_LOG = $(BUILD_DIR)/installer-gui64.log
.PHONY: installer-gui64-test
installer-gui64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the installed disks boot with the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(INSTALLERGUI64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS),installer)
	$(call put-boot,$(INSTALLERGUI64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/installer-gui-test.sh $(ISO64_IMG) $(INSTALLERGUI64_LOG).disk $(INSTALLERGUI64_LOG)
	@echo "installer-gui64-test passed"

# Two kernels, A and B (K132), and a recovery start (K133): a disk laid
# out as `install` makes one, booted by itself four times - B tried and
# marked good, a new A put there by `kernels try`, A broken and given up
# on after one try, a recovery start - then three times more by BIOS,
# the same disk with the BIOS loader's boot code (K134's BIOS half): a
# try marked good, a broken try, and back (scripts/ab-test.sh).
AB64_LOG = $(BUILD_DIR)/ab64.log
ab64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the A/B kernels are the UEFI loader's, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(AB64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS))
	$(call put-boot,$(AB64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) OVMF=$(OVMF) LOADER=$(UEFI_EFI) KERNEL=$(ISO64_DIR)/kernel/kernel.elf MKFS_FAT=$(MKFS_FAT) \
	    MBR=$(MBR_BIN) DISKBOOT=$(DISKBOOT_BIN) STAGE2=$(STAGE2_BIN) \
	    $(KERNEL64_DIR)/scripts/ab-test.sh $(AB64_LOG).disk $(AB64_LOG)
	@echo "ab64-test passed"

# The system disk's EFI system partition at /efi (J67, j67-taajfs-1,
# tools/efi-test.sh): an installed disk started by UEFI, its partition
# served by the efi service - read by ls and cat, written by the shell,
# kernels through it, and out of reach of a program not given it; then
# mtools reads what was written, and fsck.fat finds it clean.
EFI64_LOG = $(BUILD_DIR)/efi64.log
.PHONY: efi64-test
efi64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the installed disk boots with the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(EFI64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS))
	$(call put-boot,$(EFI64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) OVMF=$(OVMF) LOADER=$(UEFI_EFI) KERNEL=$(ISO64_DIR)/kernel/kernel.elf MKFS_FAT=$(MKFS_FAT) \
	    sh tools/efi-test.sh $(EFI64_LOG).disk $(EFI64_LOG) $(KERNEL64_DIR)/scripts
	@echo "efi64-test passed"

# A system update carrying a kernel (J102, j102-pkg-1, tools/pkgkernel-test.sh):
# an installed disk by UEFI whose TaajFS holds an update kept - kernel
# 0.1.0 -> 0.2.0 tried in slot B, pkgk 0.1.0 -> 0.2.0 - as pkg system
# update and its staging step leave it (that step is not decided yet,
# so the host writes its result). Four boots: B tried and marked good
# with the packages, the packages' mark first, the kernel's, then
# kernel.good and `pkg system confirm` (pkg put on the disk for it); the loader's fallback
# after the packages' mark putting the versions before back; a crash
# within the grace marking nothing, and the start after going back with
# both.
PKGKERNEL64_LOG = $(BUILD_DIR)/pkgkernel64.log
.PHONY: pkgkernel64-test
pkgkernel64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the installed disk boots with the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(PKGKERNEL64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS),pkg)
	$(call put-boot,$(PKGKERNEL64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) OVMF=$(OVMF) LOADER=$(UEFI_EFI) KERNEL=$(ISO64_DIR)/kernel/kernel.elf MKFS_FAT=$(MKFS_FAT) \
	    sh tools/pkgkernel-test.sh $(PKGKERNEL64_LOG).disk $(PKGKERNEL64_LOG) $(KERNEL64_DIR)/scripts
	@echo "pkgkernel64-test passed"

# The sound card (K47): a PC with QEMU's Intel HD Audio controller and
# output codec, recording to a WAV file; `beep` plays two tones through
# the audio service (`mixer`) and the `audio` driver, two at once too,
# and the recording is measured on the host (scripts/audio-test.sh,
# wav-tones.py, mixed-tones.py). A second codec with a microphone
# (QEMU's silence) for `record` (K48).
# A USB speaker (K240): QEMU's usb-audio on an xHCI controller, no HD
# Audio card - usbaudio is the audio service's card; QEMU's recording of
# it is measured as audio64-test's.
# The TPM (tpmd-1, K182): QEMU's tpm-tis over swtpm, then its tpm-crb
# (tpm-crb-1: the CRB interface, Intel PTT's and AMD fTPM's) - ACPI's TPM2 read
# by the kernel, locality 0's registers to tpmd, "tpm" (keyd's) and
# "tpm.check" served; tpmcheck through tpm.check, and what tpm.check must
# not do refused; then a boot without one. Passes with a message where
# swtpm is not installed. In TEST64_PARTS (MaK-WSL's 305).
TPM64_LOG = $(BUILD_DIR)/tpm64.log
.PHONY: tpm64-test
tpm64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(TPM64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/tpm-test.sh $(ISO64_IMG) $(TPM64_LOG).disk $(TPM64_LOG)
	@echo "tpm64-test passed"

# The keyring's TPM copy (k182-3): the system ring sealed to PCRs 0, 4, 7,
# 9 and the TPM's counter (j102-kernel-1), unlocked at keyd's start,
# refused with another firmware (PCR 0) and sealed again after the
# passphrase - UEFI boots (OVMF), as keyd seals nothing to a PCR 9 no
# loader measured; then a BIOS start with the TPM (nothing tried, nothing
# sealed) and a boot without a TPM; then forgotten with the TPM, its
# counter moved on and said (tpm-forget-2). Six boots, one disk, one
# swtpm state. Passes with a message where swtpm is not installed. In
# TEST64_PARTS (MaK-WSL's 305).
KEYRINGTPM64_LOG = $(BUILD_DIR)/keyringtpm64.log
.PHONY: keyringtpm64-test
keyringtpm64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the TPM copy needs a UEFI start, and the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(KEYRINGTPM64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/keyring-tpm-test.sh $(ISO64_IMG) $(KEYRINGTPM64_LOG).disk $(KEYRINGTPM64_LOG)
	@echo "keyringtpm64-test passed"

# The keyring's TPM copy sealed again for an update's kernel (J102,
# j102-reseal-1): a disk as install makes it, booted by UEFI firmware with
# a software TPM - kernels try puts a new kernel in place and keyd seals a
# copy to the PCR 9 it will measure; its first start unlocks the ring
# without the passphrase; a kernel nobody sealed for is refused
# (scripts/tpm-update-test.sh). Passes with a message without swtpm.
# In TEST64_PARTS (MaK-WSL 549). Twice: QEMU's tpm-tis, then its tpm-crb
# (tpm-crb-1), the same checks.
TPMUPDATE64_LOG = $(BUILD_DIR)/tpmupdate64.log
# put-boot's disk, and room for kernel2.elf (another kernel's size).
TPMUPDATE64_DISK_BLOCKS = 20480
OVMF_TPM_CODE = /usr/share/OVMF/OVMF_CODE_4M.fd
OVMF_TPM_VARS = /usr/share/OVMF/OVMF_VARS_4M.fd
# tools/tpm-legacy (fourth review): the copies an older keyd left, made
# on the host through swtpm's TCP port, for the upgrade boots.
TPM_LEGACY = tools/tpm-legacy/target/release/tpm-legacy
.PHONY: tpm-legacy tpmupdate64-test
tpm-legacy:
	cd tools/tpm-legacy && cargo build --release
tpmupdate64-test: iso64 cprogs64 tfstool-rs tpm-legacy
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the A/B kernels are the UEFI loader's, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(TPMUPDATE64_LOG).disk,$(TPMUPDATE64_DISK_BLOCKS))
	$(call put-boot,$(TPMUPDATE64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) TPM_LEGACY=$(TPM_LEGACY) OVMF=$(OVMF_TPM_CODE) OVMF_VARS=$(OVMF_TPM_VARS) LOADER=$(UEFI_EFI) KERNEL=$(ISO64_DIR)/kernel/kernel.elf MKFS_FAT=$(MKFS_FAT) TPM_DEVICE=tpm-tis \
	    $(KERNEL64_DIR)/scripts/tpm-update-test.sh $(TPMUPDATE64_LOG).disk $(TPMUPDATE64_LOG)
	$(call make-test-disk,$(TPMUPDATE64_LOG).crb.disk,$(TPMUPDATE64_DISK_BLOCKS))
	$(call put-boot,$(TPMUPDATE64_LOG).crb.disk)
	@TFSTOOL=$(TFSTOOL_RS) TPM_LEGACY=$(TPM_LEGACY) OVMF=$(OVMF_TPM_CODE) OVMF_VARS=$(OVMF_TPM_VARS) LOADER=$(UEFI_EFI) KERNEL=$(ISO64_DIR)/kernel/kernel.elf MKFS_FAT=$(MKFS_FAT) TPM_DEVICE=tpm-crb \
	    $(KERNEL64_DIR)/scripts/tpm-update-test.sh $(TPMUPDATE64_LOG).crb.disk $(TPMUPDATE64_LOG).crb
	@echo "tpmupdate64-test passed"

USBAUDIO64_LOG = $(BUILD_DIR)/usbaudio64.log
.PHONY: usbaudio64-test
usbaudio64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(USBAUDIO64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/usbaudio-test.sh $(ISO64_IMG) $(USBAUDIO64_LOG).disk $(USBAUDIO64_LOG)
	@echo "usbaudio64-test passed"

# Two sound cards, and the sound moved between them (K240,
# k240-switch-1): QEMU's HD Audio card and a USB speaker, each writing
# its own WAV file; `sound use usbaudio` moves a tone mid-way, the
# speaker unplugged (QMP's device_del) moves the next back, and one
# plugged in again - the chosen card - takes the sound
# (scripts/audio-switch-test.sh).
AUDIOSWITCH64_LOG = $(BUILD_DIR)/audioswitch64.log
.PHONY: audioswitch64-test
audioswitch64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(AUDIOSWITCH64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/audio-switch-test.sh $(ISO64_IMG) $(AUDIOSWITCH64_LOG).disk $(AUDIOSWITCH64_LOG)
	@echo "audioswitch64-test passed"

AUDIO64_LOG = $(BUILD_DIR)/audio64.log
.PHONY: audio64-test
audio64-test: iso64 cprogs64 tfstool-rs
	@# 16 MiB, BOOT_TEST_DISK_BLOCKS: the media player (an application,
	@# APP_PROGRAMS) left the 12 MiB disk 148 blocks free, below
	@# TEST_DISK_MIN_FREE (desktop-5's journal entry, bug 1).
	$(call make-test-disk,$(AUDIO64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),player)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/audio-test.sh $(ISO64_IMG) $(AUDIO64_LOG).disk $(AUDIO64_LOG)
	@echo "audio64-test passed"

# K239's delay and K242's surround and SoundFonts (audio-k239-k242-1):
# the same card, recorded; `soundlag click` sends clicks, each with how
# far ahead of the card it was, and the recording says when each was
# heard; a 5.1 WAV is folded to the codec's two channels by ITU's
# weights; a MIDI note is played from midi/testdata/test.sf2 (the midi
# crate's generated test bank, checked equal by its tests) -
# scripts/audio-extra-test.sh.
AUDIOEXTRA64_LOG = $(BUILD_DIR)/audioextra64.log
.PHONY: audioextra64-test
audioextra64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(AUDIOEXTRA64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/audio-extra-test.sh $(ISO64_IMG) $(AUDIOEXTRA64_LOG).disk $(AUDIOEXTRA64_LOG)
	@echo "audioextra64-test passed"

# The voice and the screen reader (K127): the same card, recorded; `say`
# speaks, `display reader on` turns the screen reader on, and the
# recording is measured on the host for a voice - its pitch, by
# autocorrelation (scripts/speech-test.sh, speech-wav.py).
SPEECH64_LOG = $(BUILD_DIR)/speech64.log
.PHONY: speech64-test
speech64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SPEECH64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/speech-test.sh $(ISO64_IMG) $(SPEECH64_LOG).disk $(SPEECH64_LOG)
	@echo "speech64-test passed"

# Films in a window (K236, video-1): the same card, recorded; `video`
# plays test-clip.avi - made by tools/make-test-avi.py (`make
# test-clip`), never downloaded - to the end, and the recording is
# measured on the host for the film's 440 Hz (scripts/video-test.sh).
# BOOT_TEST_DISK_BLOCKS, as audio64-test's: `video` is an application.
VIDEO64_LOG = $(BUILD_DIR)/video64.log
.PHONY: video64-test
video64-test: iso64 cprogs64 tfstool-rs $(TEST_CLIP)
	$(call make-test-disk,$(VIDEO64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),video)
	@$(TFSTOOL_RS) put $(VIDEO64_LOG).disk test-clip.avi $(TEST_CLIP) > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/video-test.sh $(ISO64_IMG) $(VIDEO64_LOG).disk $(VIDEO64_LOG)
	@echo "video64-test passed"

# The drawing program (K236, paint-1): two strokes dragged with the
# mouse, one undone, the picture saved and opened again; the PNG read off
# the disk and checked on the host with Python's zlib, not TheTaaJ's
# decoder (scripts/paint-test.sh).
PAINT64_LOG = $(BUILD_DIR)/paint64.log
.PHONY: paint64-test
paint64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(PAINT64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),paint)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/paint-test.sh $(ISO64_IMG) $(PAINT64_LOG).disk $(PAINT64_LOG)
	@echo "paint64-test passed"

# The address book (contacts-1, K309): three contacts made, one found and
# its phone changed, one deleted after the question, two exported through
# the chooser and read on the host as strict vCard 4.0, a vCard 3.0 file
# of two imported, all four read back after a restart from the panel
# menu (tools/app-tests/contacts-test.sh - app-template-1's place for an
# application's own test).
CONTACTS64_LOG = $(BUILD_DIR)/contacts64.log
.PHONY: contacts64-test
contacts64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(CONTACTS64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),contacts)
	@TFSTOOL=$(TFSTOOL_RS) sh tools/app-tests/contacts-test.sh $(ISO64_IMG) $(CONTACTS64_LOG).disk $(CONTACTS64_LOG)
	@echo "contacts64-test passed"

# The PDF viewer (pdf-1, K298): PDFs made on the host by
# tools/make-test-pdf.py, shown, moved through, zoomed and searched,
# their pixels checked; a damaged file, an inflation bomb and deep
# nesting contained; the renderer, run with nothing, probed for ways out
# and made to crash, lie, spin and hog memory - each stopped, the system
# fine after (scripts/pdf-test.sh).
PDF64_LOG = $(BUILD_DIR)/pdf64.log
.PHONY: pdf64-test
pdf64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(PDF64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),pdfview pdfrender)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/pdf-test.sh $(ISO64_IMG) $(PDF64_LOG).disk $(PDF64_LOG)
	@echo "pdf64-test passed"

# The file chooser (K279, chooser-1): paint with no files saves, replaces
# (asked first) and opens through the chooser's window; a second request
# at once refused; a program that ends before its save is done leaves
# the file as it was, and no FILE.saving (scripts/chooser-test.sh).
# choosecheck is the test's own program, on its disk only. And from C
# (k275-chooser-1): cchoose (libc/programs/cchoose.c, built for this test
# alone) through taaj/window.h, and notes through libtaajui's
# taaj_ui_choose_open and _save - each given windows and no files.
CHOOSER64_LOG = $(BUILD_DIR)/chooser64.log
.PHONY: chooser64-test
chooser64-test: iso64 cprogs64 taajui64 tfstool-rs
	$(call make-test-disk,$(CHOOSER64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),paint choosecheck)
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(LIBC_DIR)/programs/cchoose.c -o $(C_BIN)/cchoose.o
	@ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/cchoose.o $(LIBC_A) -o $(C_BIN)/cchoose
	$(call sign-disk-for,$(CHOOSER64_LOG).disk,cchoose=$(C_BIN)/cchoose)
	@$(TFSTOOL_RS) put $(CHOOSER64_LOG).disk bin/cchoose $(C_BIN)/cchoose > /dev/null
	$(call put-notes,$(CHOOSER64_LOG).disk,$(C_BIN)/notes)
endif
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/chooser-test.sh $(ISO64_IMG) $(CHOOSER64_LOG).disk $(CHOOSER64_LOG)
	@echo "chooser64-test passed"

# view with no FILE (chooser-view-1, K279): a picture opened through the
# chooser, a second request cancelled, a cancel with nothing shown ending
# view (scripts/chooser-view-test.sh).
CHOOSER_VIEW64_LOG = $(BUILD_DIR)/chooser-view64.log
.PHONY: chooser-view64-test
chooser-view64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(CHOOSER_VIEW64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS))
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/chooser-view-test.sh $(ISO64_IMG) $(CHOOSER_VIEW64_LOG).disk $(CHOOSER_VIEW64_LOG)
	@echo "chooser-view64-test passed"

# player and video with no FILE (chooser-media-1, K279): a sound and a
# film picked in the chooser and played through the handles it gave; a
# cancel ending video (scripts/chooser-media-test.sh). The HD Audio card
# as in audio64-test: player needs one.
CHOOSER_MEDIA64_LOG = $(BUILD_DIR)/chooser-media64.log
.PHONY: chooser-media64-test
chooser-media64-test: iso64 cprogs64 tfstool-rs $(TEST_CLIP)
	$(call make-test-disk,$(CHOOSER_MEDIA64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),player video)
	@$(TFSTOOL_RS) put $(CHOOSER_MEDIA64_LOG).disk test-clip.avi $(TEST_CLIP) > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/chooser-media-test.sh $(ISO64_IMG) $(CHOOSER_MEDIA64_LOG).disk $(CHOOSER_MEDIA64_LOG)
	@echo "chooser-media64-test passed"

# Each disk driver killed in the middle of its I/O (K82, Era 15's
# measure): four PCs at once - virtio, SATA, NVMe and USB disks - each
# driver made to die mid-write three times; every write acknowledged
# must be read back whole, in the system and on the disk image - and a
# fifth with its network card's driver made to die in the middle of a
# download, which must arrive whole (scripts/kill-test.sh).
KILL64_LOG = $(BUILD_DIR)/kill64.log
kill64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(KILL64_LOG).disk)
	$(call make-test-disk,$(KILL64_LOG).net.disk,$(HTTP_DISK_BLOCKS))
	$(call make-http-disk,$(KILL64_LOG).net.disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/kill-test.sh $(ISO64_IMG) $(KILL64_LOG).disk $(KILL64_LOG) \
	    $(KILL64_LOG).net.disk $(KILL64_LOG).net.disk.big
	@echo "kill64-test passed"

# poweroff and reboot: a PC and a q35 (ACPI), and a PC without ACPI
# (scripts/power-test.sh).
# K14's swizzle (k14-prt-3): a q35 with an e1000, the system disk and
# (usb-pin-1) an xHCI with a keyboard behind a PCI bridge, none with
# MSI - their pins followed up through the bridge to the q35's _PRT
# (scripts/prt-test.sh).
PRT64_LOG = $(BUILD_DIR)/prt64.log
prt64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the q35 boot needs the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(PRT64_LOG).disk)
	@OVMF=$(OVMF) PRT_SSDT=aml/testdata/prt-bridge-ssdt.aml $(KERNEL64_DIR)/scripts/prt-test.sh $(ISO64_IMG) $(PRT64_LOG).disk $(PRT64_LOG)
	@echo "prt64-test passed"

POWER64_LOG = $(BUILD_DIR)/power64.log
power64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the q35 boot needs the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(POWER64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) OVMF=$(OVMF) FAKE_SSDT=$(CURDIR)/tools/fake-ssdt.py $(KERNEL64_DIR)/scripts/power-test.sh x86 $(ISO64_IMG) $(POWER64_LOG).disk $(POWER64_LOG)
	@echo "power64-test passed"

# Reliability over time (K213, K214, K215): not in test64 - minutes to
# hours each. soak64: one boot kept busy for SOAK_MINUTES, sampled for
# stalls, restarts, wrong data and leaks (tools/soak.py). faults64:
# FAULTS_RUNS boots, each given a random fault at a random moment - a
# service killed, a disk driver crashed, the power cut mid-write, memory
# starved, a disk's write cache losing writes at the cut (K214,
# tools/wcache.py) - and checked for recovery (tools/faults.py). linux-faults:
# the same faults done to a Linux guest on this PC (tools/linux-faults.py;
# LINUX_KERNEL, a bzImage, and BUSYBOX, a static busybox, must be given).
# SOAK_LOCK: a lock each boot holds (the boot tests' /tmp/taaj-test64.lock
# when they may run beside).
.PHONY: soak64 faults64 linux-faults
SOAK64_LOG    = $(BUILD_DIR)/soak64.log
FAULTS64_LOG  = $(BUILD_DIR)/faults64.log
LINUX_FAULTS_LOG = $(BUILD_DIR)/linux-faults.log
SOAK_MINUTES ?= 10
SOAK_SEED    ?= 1
FAULTS_RUNS  ?= 20
# Only these kinds of fault, commas between: `FAULTS_KINDS=gone`. Empty:
# every kind but `lies` (a disk cache that lies about its FLUSHes, K214),
# which is asked for by name - `FAULTS_KINDS=cache,lies` - since it finds
# a known TaajFS gap: a newer slot mounted and refused whole while the
# older is nearly whole (`FAULTS_RUNS=1 FAULTS_KINDS=lies SOAK_SEED=60`
# shows it; journal big-usb-fault-1).
FAULTS_KINDS ?=
SOAK_LOCK    ?=
# 64 MiB (a sparse file, deleted after a run that held): the 12 MiB test
# disk has about 1 MiB free, which logd's system log alone fills in a
# quarter of an hour of load.
SOAK_DISK_BLOCKS ?= 16384
# SOAK_FAULTS: seconds between faults, on average, given to the soak's
# machine while it works (soak-faults-1): services killed and hung, init
# too, the disk's driver crashed, the power cut. None if not given.
SOAK_FAULTS  ?=
soak64: iso64 cprogs64 libc64 tfstool-rs
	$(call make-test-disk,$(SOAK64_LOG).disk,$(SOAK_DISK_BLOCKS))
	@python3 tools/soak.py $(ISO64_IMG) $(SOAK64_LOG).disk $(SOAK64_LOG) --minutes $(SOAK_MINUTES) --seed $(SOAK_SEED) \
	    --tfstool $(TFSTOOL_RS) $(if $(SOAK_FAULTS),--faults $(SOAK_FAULTS)) $(if $(SOAK_LOCK),--lock $(SOAK_LOCK))

faults64: iso64 cprogs64 libc64 tfstool-rs
	$(call make-test-disk,$(FAULTS64_LOG).disk,$(SOAK_DISK_BLOCKS))
	@python3 tools/faults.py $(ISO64_IMG) $(FAULTS64_LOG).disk $(FAULTS64_LOG) --runs $(FAULTS_RUNS) --seed $(SOAK_SEED) \
	    --tfstool $(TFSTOOL_RS) $(if $(SOAK_LOCK),--lock $(SOAK_LOCK)) $(if $(FAULTS_KINDS),--kinds $(FAULTS_KINDS))

# A disk that fails under a running machine (disk-gone-1), each way once:
# dead for good, failing for some seconds, failing its writes alone. In
# test64: files said to be kept were lost with the power, and no test had
# a disk that fails.
DISKFAIL64_LOG = $(BUILD_DIR)/diskfail64.log
.PHONY: diskfail64-test
diskfail64-test: iso64 cprogs64 libc64 tfstool-rs
	$(call make-test-disk,$(DISKFAIL64_LOG).disk,$(SOAK_DISK_BLOCKS))
	@for kind in gone fails worn; do \
	    python3 tools/faults.py $(ISO64_IMG) $(DISKFAIL64_LOG).disk $(DISKFAIL64_LOG).$$kind --runs 1 --seed 3 --kinds $$kind --tfstool $(TFSTOOL_RS) || { echo "FAIL: a disk that fails ($$kind): see $(DISKFAIL64_LOG).$$kind.report"; exit 1; }; \
	done
	@echo "diskfail64-test passed"

linux-faults:
	@python3 tools/linux-faults.py $(LINUX_KERNEL) $(BUSYBOX) $(LINUX_FAULTS_LOG) --runs $(FAULTS_RUNS) --seed $(SOAK_SEED) \
	    $(if $(SOAK_LOCK),--lock $(SOAK_LOCK)) $(if $(FAULTS_KINDS),--kinds $(FAULTS_KINDS))

# Paged memory, pages given back, swap (K88, K89, E5): a 192 MiB machine
# whose disk has room for /var/swap (scripts/swap-test.sh), on both CPUs.
# The swap tests' disk, in 4 KiB blocks: 512 MiB, sparse on the host.
# swapd's file is never bigger than its volume (swapd-keep-1). A heap
# of 160 MiB takes about 191 MiB of it in pieces that double, and the
# services' heaps (swap-default-1) take more: 192 MiB was not enough.
SWAP_TEST_DISK_BLOCKS = 131072
SWAP64_LOG = $(BUILD_DIR)/swap64.log
swap64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SWAP64_LOG).disk,$(SWAP_TEST_DISK_BLOCKS))
	@$(KERNEL64_DIR)/scripts/swap-test.sh x86_64 $(ISO64_IMG) $(SWAP64_LOG).disk $(SWAP64_LOG)
	@echo "swap64-test passed"

# A program's heap made of swap (K208): heapswap's heap of swapd's paged
# objects, measured against reserved memory, then 160 MiB of it on a
# 192 MiB machine pushed out to /var/swap and read back
# (scripts/heapswap-test.sh), on both CPUs.
HEAPSWAP64_LOG = $(BUILD_DIR)/heapswap64.log
heapswap64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(HEAPSWAP64_LOG).disk,$(SWAP_TEST_DISK_BLOCKS))
	@$(KERNEL64_DIR)/scripts/heapswap-test.sh x86_64 $(ISO64_IMG) $(HEAPSWAP64_LOG).disk $(HEAPSWAP64_LOG)
	@echo "heapswap64-test passed"

# Programs paged in from their files (J29 part 2): a big program started
# from a file, the file written over while it runs - it keeps the old
# bytes, the next start has the new - each paged object's pages asked
# for fewer than it has; mmap through the same objects
# (scripts/paged-test.sh), on both CPUs.
PAGED64_LOG = $(BUILD_DIR)/paged64.log
# 128 MiB, sparse: the 6 MiB program twice, 8 MiB written and removed
# while the old bytes are held, and a 6 MiB copy to map.
PAGED_TEST_DISK_BLOCKS = 32768
PAGED_A64_LOG = $(BUILD_DIR)/aarch64/paged.log
.PHONY: paged64-test aarch64-paged-test
paged64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(PAGED64_LOG).disk,$(PAGED_TEST_DISK_BLOCKS),$(PAGED_PROGRAMS))
	@$(KERNEL64_DIR)/scripts/paged-test.sh x86_64 $(ISO64_IMG) $(PAGED64_LOG).disk $(PAGED64_LOG)
	@echo "paged64-test passed"

# Swap's budget per program and swap on a full disk (K290, K288,
# swap-limits-1): one program refused past its budget in a second
# session of its own while another swaps; then the disk filled, swapd's
# pages given back, nothing hanging, and swap taken again after a
# delete (scripts/swaplimit-test.sh), on both CPUs. The swap tests'
# disk: 512 MiB, so each program's budget is 256 MiB.
SWAPLIMIT64_LOG = $(BUILD_DIR)/swaplimit64.log
SWAPLIMIT_A64_LOG = $(BUILD_DIR)/aarch64/swaplimit.log
.PHONY: swaplimit64-test aarch64-swaplimit-test
swaplimit64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SWAPLIMIT64_LOG).disk,$(SWAP_TEST_DISK_BLOCKS))
	@$(KERNEL64_DIR)/scripts/swaplimit-test.sh x86_64 $(ISO64_IMG) $(SWAPLIMIT64_LOG).disk $(SWAPLIMIT64_LOG)
	@echo "swaplimit64-test passed"

# Paged programs through a restart of their pager (k88-restart-1): a
# pager of the test's own closed - EFAULT after the wait for a new one,
# at once when told none will come; then three programs paged from the
# file service and fs killed: two read on through the restart, every
# word right, and one whose file was written over before the kill ends
# by SIGBUS (scripts/pagerrestart-test.sh).
PAGERRESTART64_LOG = $(BUILD_DIR)/pagerrestart64.log
.PHONY: pagerrestart64-test
pagerrestart64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(PAGERRESTART64_LOG).disk,$(PAGED_TEST_DISK_BLOCKS),$(PAGED_DISK_PROGRAMS))
	@$(KERNEL64_DIR)/scripts/pagerrestart-test.sh x86_64 $(ISO64_IMG) $(PAGERRESTART64_LOG).disk $(PAGERRESTART64_LOG)
	@echo "pagerrestart64-test passed"

# Code made at run time (jit-1, the user's option A): jitcheck writes
# `return 42` into an anonymous page, makes it read-and-run with
# mprotect and calls it; code stays code, write-and-run and files are
# refused; jitdeny, with no jit handle, is refused every PROT_EXEC
# (scripts/jit-test.sh), on both CPUs.
JIT64_LOG = $(BUILD_DIR)/jit64.log
jit64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(JIT64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/jit-test.sh x86_64 $(ISO64_IMG) $(JIT64_LOG).disk $(JIT64_LOG)
	@echo "jit64-test passed"

# No memory left (K86, memory-manager-1): memd ends the program that took
# it, and no service (scripts/memory-manager-test.sh), on both CPUs.
MEMMANAGER64_LOG = $(BUILD_DIR)/memmanager64.log
MEMMANAGER_A64_LOG = $(BUILD_DIR)/aarch64/memmanager.log
.PHONY: memmanager64-test aarch64-memmanager-test
memmanager64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(MEMMANAGER64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/memory-manager-test.sh x86_64 $(ISO64_IMG) $(MEMMANAGER64_LOG).disk $(MEMMANAGER64_LOG)
	@echo "memmanager64-test passed"

# The keyring (K182): keys used through keyd's channels, kept on the disk
# sealed under a passphrase's key, found again at the next boot
# (scripts/keyring-test.sh), on both CPUs.
KEYRING64_LOG = $(BUILD_DIR)/keyring64.log
KEYRING_A64_LOG = $(BUILD_DIR)/aarch64/keyring.log
keyring64-test: iso64 cprogs64 tfstool-rs
	@# BOOT_PUT_DISK_BLOCKS (24 MiB): its second boot puts pkg and a package
	@# on it (keyring-pq-1). At 4096 blocks, on main of 2026-12-13, 116 were
	@# left free of the 192 the script asks (crypto-chain-c1).
	$(call make-test-disk,$(KEYRING64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS),pkg)
	@PKG=$(USER_BIN)/pkg PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/keyring-test.sh x86_64 $(ISO64_IMG) $(KEYRING64_LOG).disk $(KEYRING64_LOG)
	@echo "keyring64-test passed"

# Signed programs (K106): the test disk's /bin/signed read on the host,
# then checked on the machine by signcheck - each program signed, and a
# changed, unlisted, outside-/bin or unsealed image not.
SIGNCHECK64_LOG = $(BUILD_DIR)/signcheck64.log
signcheck64-test: iso64 cprogs64 tfstool-rs
	@# pkg on it, and room for the publishers' packages (publishers-1).
	$(call make-test-disk,$(SIGNCHECK64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS),pkg)
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(PKGTOOL) $(KERNEL64_DIR)/scripts/signcheck-test.sh x86_64 $(ISO64_IMG) $(SIGNCHECK64_LOG).disk $(SIGNCHECK64_LOG) \
	    $(SIGNING_KEY).pub $(USER_BIN)/ls
	@echo "signcheck64-test passed"

# /system read-only for an ordinary user (users-system-1, the user's
# decision of 2026-12-22): DISK gets a package of one file,
# share/probe ("probe: the system, read only"), signed by the build's
# key (which the test disks trust) and in use - users64-test's bob and
# sshusers64-test's ann read it in /system, and bob cannot write it.
# Any other package in use on DISK is replaced: test disks have none.
define put-probe-package
	@rm -rf $(1).probe && mkdir -p $(1).probe
	@echo "probe: the system, read only" > $(1).probe/probe
	@$(PKGTOOL) pack $(1).probe/probe-1.0.0.pkg --key $(SIGNING_KEY).seed --name probe --version 1.0.0 \
	    --summary "the tests' /system probe" --dir share --file share/probe=$(1).probe/probe > /dev/null
	@echo "probe 1.0.0" > $(1).probe/active
	@$(TFSTOOL_RS) put $(1) packages/probe-1.0.0.pkg $(1).probe/probe-1.0.0.pkg > /dev/null
	@$(TFSTOOL_RS) rm $(1) packages/active > /dev/null 2>&1; true
	@$(TFSTOOL_RS) put $(1) packages/active $(1).probe/active > /dev/null
	@rm -rf $(1).probe
endef

# A package with a program and its menu entry (j99-system-1, J99 with
# K275): DISK gets `pcounter` 1.0.0 - bin/pcounter, a copy of BIN's
# counter, and apps/pcounter.entry ("Package counter") - with the
# manifest "uses windows", signed by the build's key (which the test
# disks trust) and in use. gui-test.sh finds it in the menu, starts it,
# and sees the shell start it from /system/bin, signed by its package,
# and its window open. Any other package in use on DISK is replaced:
# test disks have none.
# gaps-1: the package carries bin/video too, another copy of counter -
# no gui test disk has the system's video (an APP_PROGRAMS one) - and
# the disk a film's name, 0films/clip.avi (0films the root's first
# row): Files opens it with `video` (gui::launcher::opener), found only
# in /system/bin, checked against its package's signed hash and given
# "windows" by its package's manifest - since files-launch-1 (in
# stack-batch-2) asked of the desk, the shell starting it.
define put-menu-package
	@rm -rf $(1).menu && mkdir -p $(1).menu
	@printf 'program pcounter\nname Package counter\n' > $(1).menu/pcounter.entry
	@printf 'uses windows\n' > $(1).menu/manifest
	@$(PKGTOOL) pack $(1).menu/pcounter-1.0.0.pkg --key $(SIGNING_KEY).seed --name pcounter --version 1.0.0 \
	    --summary "the tests' package with a menu entry" --manifest $(1).menu/manifest --dir bin --dir apps \
	    --file bin/pcounter=$(2)/counter --file bin/video=$(2)/counter --file apps/pcounter.entry=$(1).menu/pcounter.entry > /dev/null
	@printf 'not a film: only its name is read\n' > $(1).menu/clip.avi
	@$(TFSTOOL_RS) mkdir $(1) 0films > /dev/null && $(TFSTOOL_RS) put $(1) 0films/clip.avi $(1).menu/clip.avi > /dev/null
	@echo "pcounter 1.0.0" > $(1).menu/active
	@$(TFSTOOL_RS) put $(1) packages/pcounter-1.0.0.pkg $(1).menu/pcounter-1.0.0.pkg > /dev/null
	@$(TFSTOOL_RS) rm $(1) packages/active > /dev/null 2>&1; true
	@$(TFSTOOL_RS) put $(1) packages/active $(1).menu/active > /dev/null
	@rm -rf $(1).menu
endef

# Files' Open (files-launch-1): /0open - the root's first row - with a
# picture, a.png (user/icons' picture.png), and a text of two lines,
# b.txt. gui-test.sh opens each from Files: view and edit, started by
# the terminal's shell as the desk starts them.
define put-open-files
	@printf 'first line\nsecond line\n' > $(1).b.txt
	@$(TFSTOOL_RS) mkdir $(1) 0open > /dev/null && $(TFSTOOL_RS) put $(1) 0open/a.png user/icons/picture.png > /dev/null \
	    && $(TFSTOOL_RS) put $(1) 0open/b.txt $(1).b.txt > /dev/null
	@rm -f $(1).b.txt
endef

# Users and the log-in (K108, users-1 to 3): a user list made in the
# shell, a log-in at the next start, an administrator's session and a
# user's with only their view of the disk, no password logged, and a
# damaged list that never starts without a log-in
# (scripts/users-test.sh: three boots on one disk).
USERS64_LOG = $(BUILD_DIR)/users64.log
users64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(USERS64_LOG).disk)
	$(call put-probe-package,$(USERS64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/users-test.sh $(ISO64_IMG) $(USERS64_LOG).disk $(USERS64_LOG)
	@echo "users64-test passed"

# K109: a system disk encrypted for its users, unlocked at the log-in.
# The test disk is made on the host as ann's (her slot the first, as
# `install` makes one): every tfstool and pkgtool line opens it with
# her password, from a file that is deleted once the test has passed.
# The test (crypt-root-test.sh): the disk locked until the log-in, a
# wrong password refused, the right one unlocks; slots kept with the
# users; the image holds none of its files' words.
CRYPT_ROOT64_LOG = $(BUILD_DIR)/crypt-root64.log
crypt-root64-test: export TFSTOOL_USER = ann
crypt-root64-test: export TFSTOOL_PASSWORD_FILE = $(CRYPT_ROOT64_LOG).pw
# tfstool-rs: it builds tfstool and pkgtool, which make this disk with
# --encrypt=users and the user's password (an older tfstool, left by
# another tree, takes "users" for a key slot's name, and wants a key).
crypt-root64-test: iso64 cprogs64 tfstool-rs
	@printf 'sesame-ann-7\n' > $(CRYPT_ROOT64_LOG).pw
	$(call make-test-disk,$(CRYPT_ROOT64_LOG).disk,,,--encrypt=users)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/crypt-root-test.sh $(ISO64_IMG) $(CRYPT_ROOT64_LOG).disk $(CRYPT_ROOT64_LOG)
	@rm -f $(CRYPT_ROOT64_LOG).pw
	@echo "crypt-root64-test passed"

# K109's key kept across an fs restart (k109key-1, tools/crypt-restart-
# test.sh): the disk unlocked once at the log-in; `service restart fs`
# and `service kill fs` each followed by fs opening it again with the
# key kept in its hold, no log-in asked; locked again after a power-off;
# fsck'd clean here. Both architectures.
CRYPT_RESTART64_LOG = $(BUILD_DIR)/crypt-restart64.log
CRYPT_RESTART_A64_LOG = $(BUILD_DIR)/aarch64/crypt-restart.log
crypt-restart64-test: export TFSTOOL_USER = ann
crypt-restart64-test: export TFSTOOL_PASSWORD_FILE = $(CRYPT_RESTART64_LOG).pw
crypt-restart64-test: iso64 cprogs64 tfstool-rs
	@printf 'sesame-ann-7\n' > $(CRYPT_RESTART64_LOG).pw
	$(call make-test-disk,$(CRYPT_RESTART64_LOG).disk,,,--encrypt=users)
	@sh tools/crypt-restart-test.sh x86_64 $(ISO64_IMG) $(CRYPT_RESTART64_LOG).disk $(CRYPT_RESTART64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@rm -f $(CRYPT_RESTART64_LOG).pw
	@echo "crypt-restart64-test passed"

# Per-user keys (K184, k184-2): a system disk made with
# --encrypt=users --user-keys as ann's; bob's home sealed with a key from
# his own key ring, given for his session only (scripts/user-keys-test.sh).
USER_KEYS64_LOG = $(BUILD_DIR)/user-keys64.log
user-keys64-test: export TFSTOOL_USER = ann
user-keys64-test: export TFSTOOL_PASSWORD_FILE = $(USER_KEYS64_LOG).pw
user-keys64-test: iso64 cprogs64 tfstool-rs
	@printf 'sesame-ann-7\n' > $(USER_KEYS64_LOG).pw
	$(call make-test-disk,$(USER_KEYS64_LOG).disk,,,--encrypt=users --user-keys)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/user-keys-test.sh $(ISO64_IMG) $(USER_KEYS64_LOG).disk $(USER_KEYS64_LOG)
	@rm -f $(USER_KEYS64_LOG).pw
	@echo "user-keys64-test passed"

# Files while the disk's driver is stopped as hung (K186): written and
# timed in the background, the driver silent until init replaces it,
# every file and its time checked (scripts/stall-test.sh), on both CPUs.
STALL64_LOG = $(BUILD_DIR)/stall64.log
STALL_A64_LOG = $(BUILD_DIR)/aarch64/stall.log
stall64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(STALL64_LOG).disk,32768)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/stall-test.sh x86_64 $(ISO64_IMG) $(STALL64_LOG).disk $(STALL64_LOG)
	@echo "stall64-test passed"

# The system log (K136): logd keeps what the kernel and the programs
# write in /var/log/system.log, read with `log`, kept across a switch-off
# (scripts/log-test.sh).
LOG64_LOG = $(BUILD_DIR)/log64.log
log64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(LOG64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/log-test.sh x86_64 $(ISO64_IMG) $(LOG64_LOG).disk $(LOG64_LOG)
	@echo "log64-test passed"

# The system log on a nearly full disk (logd-space-1; soak-1's Bugs 2):
# 3 MiB of log on a disk with 1.2 MiB free - logd gives space back, and
# a program's write still succeeds (scripts/logspace-test.sh).
LOGSPACE64_LOG = $(BUILD_DIR)/logspace64.log
logspace64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(LOGSPACE64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/logspace-test.sh $(ISO64_IMG) $(LOGSPACE64_LOG).disk $(LOGSPACE64_LOG)
	@echo "logspace64-test passed"

# `top` (K141): the processes' CPU, memory, threads and handles,
# refreshed (scripts/top-test.sh).
# Hibernation's first step (K245): an image of memory written, sealed,
# and checked on the next boot (scripts/hibernate-test.sh), on a test
# disk big enough for it (256 MiB of blocks).
HIBERNATE64_LOG = $(BUILD_DIR)/hibernate64.log
.PHONY: hibernate64-test hibernate64-uefi-test
hibernate64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(HIBERNATE64_LOG).disk,65536)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/hibernate-test.sh $(ISO64_IMG) $(HIBERNATE64_LOG).disk $(HIBERNATE64_LOG)
	@echo "hibernate64-test passed"

# K245's resume after log-in (k245-user-1): a session hibernated by the
# power button, sealed with its user's own ring, resumed only at that
# user's log-in; an administrator's too, the waiting session said on the
# log-in's screen and never written over by another's (k220-k245-1)
# (hibernate-user-test.sh). 384 MiB of disk: a refused image is kept as
# /var/hibernate.failed (42d13e65c, k220-k245-1's review), ~100 MiB, and
# the sixth boot's new image must fit beside it (stack-night-2's full
# test: "writing /var/hibernate failed at page 6688" on 256 MiB).
HIBERNATE_USER64_LOG = $(BUILD_DIR)/hibernate-user64.log
.PHONY: hibernate-user64-test
hibernate-user64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(HIBERNATE_USER64_LOG).disk,98304)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/hibernate-user-test.sh $(ISO64_IMG) $(HIBERNATE_USER64_LOG).disk $(HIBERNATE_USER64_LOG)
	@echo "hibernate-user64-test passed"

# The same through the UEFI loader (K135, k135-kaslr-3): it moves the
# kernel's addresses to a random 2 MiB step on every boot, so the boot
# that resumes runs its kernel elsewhere than the one that hibernated -
# and must jump into the image's kernel at the image's own address. The
# script checks each boot's kernel line says it was moved.
HIBERNATE64_UEFI_LOG = $(BUILD_DIR)/hibernate64-uefi.log
hibernate64-uefi-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(HIBERNATE64_UEFI_LOG).disk,65536)
	@QEMU_ARGS="-bios $(OVMF)" UEFI=1 TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/hibernate-test.sh $(ISO64_IMG) $(HIBERNATE64_UEFI_LOG).disk $(HIBERNATE64_UEFI_LOG)
	@echo "hibernate64-uefi-test passed"

# The CPUs' power policy (K157, k157-cpu-power-1): cpupower holds the
# kernel's cpu-power handle and sets the idle and speed limits from the
# profile; CPUID leaf 5's states where there is no _CST (TCG's -cpu max),
# halt only without MONITOR; the counters rise; the shell's cpupower is
# refused (scripts/cpupower-test.sh). Two boots, emulated.
CPUPOWER64_LOG = $(BUILD_DIR)/cpupower64.log
cpupower64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(CPUPOWER64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/cpupower-test.sh $(ISO64_IMG) $(CPUPOWER64_LOG).disk $(CPUPOWER64_LOG)
	@echo "cpupower64-test passed"

TOP64_LOG = $(BUILD_DIR)/top64.log
top64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(TOP64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/top-test.sh x86_64 $(ISO64_IMG) $(TOP64_LOG).disk $(TOP64_LOG)
	@echo "top64-test passed"


# `sysinfo` and `lsdev` (K227): what the system is and runs on, and the
# PCI devices with their drivers - by BIOS (SMBIOS found by the kernel)
# and by UEFI (SMBIOS passed by the loader); scripts/sysinfo-test.sh.
SYSINFO64_LOG = $(BUILD_DIR)/sysinfo64.log
sysinfo64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SYSINFO64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/sysinfo-test.sh x86_64 $(ISO64_IMG) $(SYSINFO64_LOG).disk $(SYSINFO64_LOG)
	@$(KERNEL64_DIR)/scripts/sysinfo-test.sh x86_64 $(ISO64_IMG) $(SYSINFO64_LOG).disk $(SYSINFO64_LOG).uefi $(OVMF)
	@echo "sysinfo64-test passed"

# The volume kept across boots (K237, volume-kept-1): `volume` writes
# settingsd's audio.volume, volumed puts it on the mixer at the next start
# and whenever it changes (scripts/volumekept-test.sh), two boots with an
# HD Audio card whose sound goes nowhere.
VOLUMEKEPT64_LOG = $(BUILD_DIR)/volumekept64.log
.PHONY: volumekept64-test
volumekept64-test: iso64 tfstool-rs
	$(call make-test-disk,$(VOLUMEKEPT64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/volumekept-test.sh $(ISO64_IMG) $(VOLUMEKEPT64_LOG).disk $(VOLUMEKEPT64_LOG)
	@echo "volumekept64-test passed"

# The screen-off time kept (K244, settings-kept-1): read from settingsd,
# watched, written by `display blank N`, and read again on the next boot.
SCREENOFF64_LOG = $(BUILD_DIR)/screenoff64.log
screenoff64-test: iso64 tfstool-rs
	$(call make-test-disk,$(SCREENOFF64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/screenoff-test.sh $(ISO64_IMG) $(SCREENOFF64_LOG).disk $(SCREENOFF64_LOG)
	@echo "screenoff64-test passed"

# ACPI thermal zones (K243, thermal-1): fake ones given to QEMU in an
# SSDT (tools/fake-ssdt.py, -acpitable) - a warm zone's fan and passive
# cooling, a critical one's clean switch-off through init.
THERMAL64_LOG = $(BUILD_DIR)/thermal64.log
thermal64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(THERMAL64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/thermal-test.sh $(ISO64_IMG) $(THERMAL64_LOG).disk $(THERMAL64_LOG) $(CURDIR)/tools/fake-ssdt.py
	@echo "thermal64-test passed"

# Platform devices (platform-dev-1, K220): controllers only the AML
# describes (tools/fake-ssdt.py --platform), on a pc-dimm that is not
# RAM - power asks the kernel for each through the platform handle; two
# granted and driven (gpio, i2chid), three refused, each for its reason.
PLATFORM64_LOG = $(BUILD_DIR)/platform64.log
.PHONY: platform64-test
platform64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(PLATFORM64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/platform-test.sh $(ISO64_IMG) $(PLATFORM64_LOG).disk $(PLATFORM64_LOG) $(CURDIR)/tools/fake-ssdt.py
	@echo "platform64-test passed"

# Suspend to RAM (K18, suspend-1): ACPI S3 from the shell and from a
# lid's close, woken by QEMU's monitor; the shell, clock, disk and
# network checked after.
SUSPEND64_LOG = $(BUILD_DIR)/suspend64.log
suspend64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SUSPEND64_LOG).disk)
	@# Boot 3 (4 CPUs, suspend-2) runs threadcheck after the wake: not one
	@# of DISK_PROGRAMS, so put in /bin here, as the run disk has it.
	@$(call put-program,$(SUSPEND64_LOG).disk,threadcheck,$(USER_BIN)/threadcheck)
	$(call sign-disk-for,$(SUSPEND64_LOG).disk,threadcheck=$(USER_BIN)/threadcheck)
	@$(KERNEL64_DIR)/scripts/suspend-test.sh $(ISO64_IMG) $(SUSPEND64_LOG).disk $(SUSPEND64_LOG) $(CURDIR)/tools/fake-ssdt.py $(CURDIR)/tools/fake-wdat.py
	@echo "suspend64-test passed"

# The file service holds a suspend until its data is safe (fs-suspend-1,
# with suspend-3): a file written just before `suspend`, read back after
# the wake; fs ready - what it held committed, the disk flushed - before
# the sleep began (tools/fs-suspend/fs-suspend-test.sh).
FS_SUSPEND64_LOG = $(BUILD_DIR)/fs-suspend64.log
.PHONY: fs-suspend64-test
fs-suspend64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(FS_SUSPEND64_LOG).disk)
	@tools/fs-suspend/fs-suspend-test.sh $(ISO64_IMG) $(FS_SUSPEND64_LOG).disk $(FS_SUSPEND64_LOG)
	@rm -f $(FS_SUSPEND64_LOG).disk
	@echo "fs-suspend64-test passed"

# Tracing (K139): `trace` records the kernel's events on every CPU for a
# span, and shows them (scripts/trace-test.sh).
TRACE64_LOG = $(BUILD_DIR)/trace64.log
trace64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(TRACE64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/trace-test.sh x86_64 $(ISO64_IMG) $(TRACE64_LOG).disk $(TRACE64_LOG)
	@echo "trace64-test passed"


# The profiler (K140): the timer's samples of where each CPU is, by the
# kernel's functions and the programs' addresses (scripts/profile-test.sh).
PROFILE64_LOG = $(BUILD_DIR)/profile64.log
profile64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(PROFILE64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/profile-test.sh x86_64 $(ISO64_IMG) $(PROFILE64_LOG).disk $(PROFILE64_LOG)
	@echo "profile64-test passed"


# The debugger (K142): stop a program, its registers and memory, a
# breakpoint caught and gone past (scripts/debug-test.sh).
DEBUG64_LOG = $(BUILD_DIR)/debug64.log
debug64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(DEBUG64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/debug-test.sh $(ISO64_IMG) $(DEBUG64_LOG).disk $(DEBUG64_LOG)
	@echo "debug64-test passed"

# A program stopped by the debugger while it waits inside a system call
# (K262, small-kernel-1; scripts/debugwait-test.sh): a sleep and a
# receive stopped where they wait, never cut short; a step over the
# sleep's end. On x86_64 and on AArch64 (tools/on-aarch64.sh).
.PHONY: debugwait64-test
DEBUGWAIT64_LOG = $(BUILD_DIR)/debugwait64.log
debugwait64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(DEBUGWAIT64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/debugwait-test.sh $(ISO64_IMG) $(DEBUGWAIT64_LOG).disk $(DEBUGWAIT64_LOG)
	@echo "debugwait64-test passed"

# The host's gdb debugging a program on the machine (K262, debug-server-1;
# kernel64/scripts/debugserver-test.sh): debugserver on the machine, gdb
# here through a forwarded port. The program, debugee.c, is built -O0 -g
# and not stripped (TAAJ_LDFLAGS less -s): gdb reads its lines and
# variables from this copy, the machine runs the same file.
DEBUGSERVER64_LOG = $(BUILD_DIR)/debugserver64.log
DEBUGEE_C         = $(KERNEL64_DIR)/scripts/debugee.c
debugserver64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(DEBUGSERVER64_LOG).disk)
	@clang $(TAAJ_CFLAGS) -O0 -g -c $(DEBUGEE_C) -o $(C_BIN)/debugee.o
	@ld.lld $(filter-out -s,$(TAAJ_LDFLAGS)) $(C_BIN)/debugee.o $(LIBC_A) -o $(C_BIN)/debugee
	@$(call put-program,$(DEBUGSERVER64_LOG).disk,debugee,$(C_BIN)/debugee)
	$(call sign-disk-for,$(DEBUGSERVER64_LOG).disk,debugee=$(C_BIN)/debugee)
	@$(KERNEL64_DIR)/scripts/debugserver-test.sh $(ISO64_IMG) $(DEBUGSERVER64_LOG).disk $(DEBUGSERVER64_LOG) $(C_BIN)/debugee
	@echo "debugserver64-test passed"

# The host's LLDB debugging the same program through the same debugserver
# (lldb-1; kernel64/scripts/lldb-test.sh): LLDB's gdb-remote plugin, and
# what it asks beyond gdb - qRegisterInfo, qMemoryRegionInfo. LLDB is
# the lldb to run (default lldb), LLDB_LIBRARY_PATH its libraries' if it
# is not installed. No lldb on this host: skipped, and passed.
LLDB64_LOG = $(BUILD_DIR)/lldb64.log
ifneq ($(HAVE_LLDB),yes)
lldb64-test:
	@echo "lldb64-test skipped: no lldb (sudo apt install lldb, or LLDB=PATH)"
else
lldb64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(LLDB64_LOG).disk)
	@clang $(TAAJ_CFLAGS) -O0 -g -c $(DEBUGEE_C) -o $(C_BIN)/debugee.o
	@ld.lld $(filter-out -s,$(TAAJ_LDFLAGS)) $(C_BIN)/debugee.o $(LIBC_A) -o $(C_BIN)/debugee
	@$(call put-program,$(LLDB64_LOG).disk,debugee,$(C_BIN)/debugee)
	$(call sign-disk-for,$(LLDB64_LOG).disk,debugee=$(C_BIN)/debugee)
	@$(KERNEL64_DIR)/scripts/lldb-test.sh x86_64 $(ISO64_IMG) $(LLDB64_LOG).disk $(LLDB64_LOG) $(C_BIN)/debugee
	@echo "lldb64-test passed"
endif

# LLDB on TheTaaJ itself (K262 step 2, k262-2; tools/lldb-native-test.sh):
# the same session as lldb64-test's, lldb on the machine, through the
# machine's debugserver on 127.0.0.1. lldb (lldb64, 86 MB) and the
# program on a disk of 256 MiB, both signed; lldb's manifest is
# user/manifests/lldb.manifest. Needs lldb64 built (not in test64: an
# hour of compiling the first time). Then (k262-3) lldb at the prompt
# breaks into debugloop (tools/debugloop.c, built as debugee is) while it
# runs: `process interrupt`, and Ctrl+C typed at the terminal. And
# (k262-4) debugee's source lines from /src, expressions - one run in
# the program by lldb's JIT, in memory debugserver makes there (the
# kernel's op::ALLOCATE) - and bt from a signal handler in debugsignal
# (tools/debugsignal.c, built as debugee is) through the signal's frame.
DEBUGLOOP_C = tools/debugloop.c
DEBUGSIGNAL_C = tools/debugsignal.c
LLDB64_NATIVE_LOG = $(BUILD_DIR)/lldb64-native.log
lldb64-native-test: iso64 cprogs64 tfstool-rs lldb64
	$(call make-test-disk,$(LLDB64_NATIVE_LOG).disk,65536)
	@clang $(TAAJ_CFLAGS) -O0 -g -c $(DEBUGEE_C) -o $(C_BIN)/debugee.o
	@ld.lld $(filter-out -s,$(TAAJ_LDFLAGS)) $(C_BIN)/debugee.o $(LIBC_A) -o $(C_BIN)/debugee
	@clang $(TAAJ_CFLAGS) -O0 -g -c $(DEBUGLOOP_C) -o $(C_BIN)/debugloop.o
	@ld.lld $(filter-out -s,$(TAAJ_LDFLAGS)) $(C_BIN)/debugloop.o $(LIBC_A) -o $(C_BIN)/debugloop
	@clang $(TAAJ_CFLAGS) -O0 -g -c $(DEBUGSIGNAL_C) -o $(C_BIN)/debugsignal.o
	@ld.lld $(filter-out -s,$(TAAJ_LDFLAGS)) $(C_BIN)/debugsignal.o $(LIBC_A) -o $(C_BIN)/debugsignal
	@$(call put-program,$(LLDB64_NATIVE_LOG).disk,debugee,$(C_BIN)/debugee)
	@$(call put-program,$(LLDB64_NATIVE_LOG).disk,debugloop,$(C_BIN)/debugloop)
	@$(call put-program,$(LLDB64_NATIVE_LOG).disk,debugsignal,$(C_BIN)/debugsignal)
	@$(call put-program,$(LLDB64_NATIVE_LOG).disk,lldb,$(LLVM_X86_DIR)/bin/lldb)
	$(call sign-disk-for,$(LLDB64_NATIVE_LOG).disk,debugee=$(C_BIN)/debugee debugloop=$(C_BIN)/debugloop debugsignal=$(C_BIN)/debugsignal lldb=$(LLVM_X86_DIR)/bin/lldb)
	@TFSTOOL=$(TFSTOOL_RS) tools/lldb-native-test.sh x86_64 $(ISO64_IMG) $(LLDB64_NATIVE_LOG).disk $(LLDB64_NATIVE_LOG) $(C_BIN)/debugee
	@echo "lldb64-native-test passed"

# The kernel's state dump (K222): Ctrl+Alt+SysRq on the PS/2 keyboard,
# every CPU's state and backtrace (the others stopped for it by an NMI)
# and every thread's state on the serial line; the system goes on. And
# on a USB keyboard (usbhid, through usb), and on AArch64's virtio
# keyboard (hid) where QEMU has AArch64 (scripts/sysrq-test.sh).
SYSRQ64_LOG = $(BUILD_DIR)/sysrq64.log
.PHONY: sysrq64-test
sysrq64-test: iso64 cprogs64 tfstool-rs kernel-aarch64 user-aarch64 cprogs-aarch64
	$(call make-test-disk,$(SYSRQ64_LOG).disk)
	$(if $(filter yes,$(HAVE_A64)),$(call make-test-disk-from,$(SYSRQ64_LOG).a64.base,$(A64_USER_BIN),$(C_A64_BIN)))
	@$(KERNEL64_DIR)/scripts/sysrq-test.sh $(ISO64_IMG) $(SYSRQ64_LOG).disk $(SYSRQ64_LOG) $(if $(filter yes,$(HAVE_A64)),$(KERNEL_A64_IMAGE) $(SYSRQ64_LOG).a64.base)
	@echo "sysrq64-test passed"

# The same ISO, the same kernel, booted by UEFI firmware instead.
boot64-uefi-test: iso64 cprogs64 tfstool-rs | smp64-test
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@echo "Booting the 64-bit kernel headless via UEFI (serial log: $(UEFI64_LOG))..."
	$(call make-test-disk,$(UEFI64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS))
	@DISK=$(UEFI64_LOG).disk QEMU_ARGS="-bios $(OVMF)" KEYS="$(TEST_KEYS)" $(KERNEL64_DIR)/scripts/qemu-boot.sh $(ISO64_IMG) $(UEFI64_LOG) 30
	@DISK=$(UEFI64_LOG).disk TFSTOOL=$(TFSTOOL_RS) CWORDS_HOST=$(CWORDS_HOST) CWORDS_TAAJ=$(C_BIN)/cwords CPRIMES_HOST=$(CPRIMES_HOST) CPRIMES_LIMIT=$(CPRIMES_LIMIT) TYPED="$(TEST_TYPED)" EXPECT="$(TEST_EXPECT)" SCREEN_MAX_INK=700 \
	    $(KERNEL64_DIR)/scripts/check-boot.sh $(UEFI64_LOG) UEFI
	@echo "boot64-uefi-test passed"

# The UEFI loader's boot menu (K133, journal entry 256): an ESP with a
# menu.cfg, booted three times, as far as the kernel's first lines -
# the first entry after the timeout, "2" typed for one with a command
# line, "3" for a kernel that is not there (scripts/uefi-menu-test.sh).
uefi-menu64-test: iso64
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@$(KERNEL64_DIR)/scripts/uefi-menu-test.sh $(ISO64_DIR) $(BUILD_DIR) $(OVMF)
	@echo "uefi-menu64-test passed"

# The BIOS loader's boot menu (K133, k133-bios-1): the same menu.cfg in
# the CD's ISO 9660 tree, booted by the PC's BIOS - stage 2 reads it -
# four times as uefi-menu64-test does, and once with no menu.cfg, which
# must boot as it always did (scripts/bios-menu-test.sh).
bios-menu64-test: iso64
	@$(KERNEL64_DIR)/scripts/bios-menu-test.sh $(ISO64_DIR) $(BUILD_DIR)
	@echo "bios-menu64-test passed"

# Secure Boot and measured boot (K107): OVMF's Secure Boot firmware with
# its test key, a TPM from swtpm; the signed loader runs and the unsigned
# one does not, the loader boots only a kernel whose signature is good,
# and PCR 9 is the kernel's measurement (scripts/secureboot-test.sh).
secureboot64-test: iso64
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@$(KERNEL64_DIR)/scripts/secureboot-test.sh x86_64 $(ISO64_DIR) $(BUILD_DIR) $(KERNEL_KEY).pub
	@echo "secureboot64-test passed"

# The last boot's crash, kept by the firmware (K224): the UEFI variable
# TaajCrash, planted by the loader (crashrec=plant) and written by the
# kernel through SetVariable (crashrec=write), each handed to the next
# boot's kernel once and deleted (scripts/crashrec-test.sh).
crashrec64-test: iso64
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@$(KERNEL64_DIR)/scripts/crashrec-test.sh x86_64 $(ISO64_DIR) $(BUILD_DIR)
	@echo "crashrec64-test passed"

# Every way the kernel stops leaves its last words in the firmware (K224,
# crash-words-2): a CPU exception (fault-ud) and init's end (fault-init),
# written as the kernel halts (scripts/crashstop-test.sh).
crashstop64-test: iso64 $(KERNEL_SIGN)
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@KERNEL_SIGN=$(KERNEL_SIGN) KERNEL_KEY=$(KERNEL_KEY) $(KERNEL64_DIR)/scripts/crashstop-test.sh $(ISO64_DIR) $(BUILD_DIR)
	@echo "crashstop64-test passed"

# The kernel's log over the network (K225, netdebug-1): with netdebug= on
# the command line the kernel keeps the Intel card and sends its log, and
# a stopping kernel's last words, to the host as UDP (tools/netdebug.py;
# scripts/netdebug-test.sh): two UEFI boots, the usual kernel and fault-ud.
.PHONY: netdebug64-test
netdebug64-test: iso64 $(KERNEL_SIGN)
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@KERNEL_SIGN=$(KERNEL_SIGN) KERNEL_KEY=$(KERNEL_KEY) $(KERNEL64_DIR)/scripts/netdebug-test.sh $(ISO64_DIR) $(BUILD_DIR)
	@echo "netdebug64-test passed"

# The other cards the kernel can keep for it (K225, k225-netdebug-1): one
# short UEFI boot each - the 82574L (QEMU's e1000e), an RTL8139, a modern
# and a legacy virtio card - until the host has the card's line and the
# boot's first lines before it (scripts/netdebug-test.sh cards); and
# (k225-rest-1) the 82574L on the I219's rings, a kernel built with
# netdebug-i219-rings (QEMU has no I219).
.PHONY: netdebug-cards64-test
netdebug-cards64-test: iso64 $(KERNEL_SIGN)
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@KERNEL_SIGN=$(KERNEL_SIGN) KERNEL_KEY=$(KERNEL_KEY) $(KERNEL64_DIR)/scripts/netdebug-test.sh $(ISO64_DIR) $(BUILD_DIR) cards
	@echo "netdebug-cards64-test passed"

# A panic's last words, kept by the firmware (K224, the kernel's half):
# a kernel built to panic writes them into TaajCrash; after a warm reset
# they are logged once, after a power cut the firmware's are; then the
# variable is gone (scripts/crashwords-test.sh).
crashwords64-test: iso64 $(KERNEL_SIGN)
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@KERNEL_SIGN=$(KERNEL_SIGN) KERNEL_KEY=$(KERNEL_KEY) $(KERNEL64_DIR)/scripts/crashwords-test.sh $(ISO64_DIR) $(BUILD_DIR)
	@echo "crashwords64-test passed"

# A relocatable kernel (K135): the UEFI loader puts the kernel where the
# firmware has room, and at a random place with "place=random" - booted
# four times to the kernel's idle loop, each finding its image whole
# (scripts/uefi-place-test.sh).
uefi-place64-test: iso64
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the UEFI loader needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@$(KERNEL64_DIR)/scripts/uefi-place-test.sh $(ISO64_DIR) $(BUILD_DIR) $(OVMF)
	@echo "uefi-place64-test passed"

# The other numbers of CPUs. The two boots above have 4, and do
# everything; these only boot, with one CPU (nothing to start), with
# two, and with 20 - more than the 16 the kernel used until K74 (journal
# entry 251), when the rest were left asleep; now all 20 run.
#
# The 20-CPU boot needs 20 boot slots at once, and while it waits for
# them it holds boot-slots.sh's gate, so no other boot can start. It once
# waited behind boot64-test's typed boot, 7 minutes long, and the whole
# suite stood still for 6 of them, with boot64-uefi-test, as long, queued
# behind (journal entry 108). So the two typed boots wait for smp64-test
# (an order-only prerequisite, about 20 s), and its 20-CPU boot comes first.
SMP64_LOG = $(BUILD_DIR)/smp64
smp64-test: iso64
	@for cpus in 20 2 1; do \
	    echo "Booting the 64-bit kernel with $$cpus CPU(s) (serial log: $(SMP64_LOG)-$$cpus.log)..."; \
	    SMP=$$cpus $(KERNEL64_DIR)/scripts/qemu-boot.sh $(ISO64_IMG) $(SMP64_LOG)-$$cpus.log 40; \
	    SMP=$$cpus SCREEN_MAX_INK=700 $(KERNEL64_DIR)/scripts/check-boot.sh $(SMP64_LOG)-$$cpus.log BIOS > $(SMP64_LOG)-$$cpus.out \
	        || { tail -5 $(SMP64_LOG)-$$cpus.out; echo "FAIL: with $$cpus CPU(s) (all of it in $(SMP64_LOG)-$$cpus.out)"; exit 1; }; \
	done
	@! grep -q "left asleep" $(SMP64_LOG)-20.log \
	    || { echo "FAIL: 20 CPUs: the kernel left some asleep (it uses up to 256 since K74)"; exit 1; }
	@echo "smp64-test passed"

# NUMA (K256): a machine of four nodes in a ring, one CPU and a quarter
# of the memory each, and their distances (QEMU's -numa node and -numa
# dist: the SRAT and the SLIT on the PC, the device tree's numa-node-id
# and distance map on AArch64). The kernel must say the nodes, the
# distances, each node's order for frames and its CPUs, and its
# self-test must find each CPU's frames on its own node and the last
# CPU's node's memory still reachable with that CPU offline. The PC's
# boot under KVM where there is one, and emulated (TCG); its whole boot
# checked as smp64-test checks one.
NUMA64_LOG = $(BUILD_DIR)/numa64
.PHONY: numa64-test aarch64-numa-test
numa64-test: iso64
	@echo "Booting the 64-bit kernel on four NUMA nodes ($(TAAJ_ACCEL); serial log: $(NUMA64_LOG)-$(TAAJ_ACCEL).log)..."
	@$(KERNEL64_DIR)/scripts/numa-test.sh x86_64 $(ISO64_IMG) $(NUMA64_LOG)-$(TAAJ_ACCEL).log $(TAAJ_ACCEL)
ifeq ($(TAAJ_ACCEL),kvm)
	@echo "Booting it again, emulated (serial log: $(NUMA64_LOG)-tcg.log)..."
	@$(KERNEL64_DIR)/scripts/numa-test.sh x86_64 $(ISO64_IMG) $(NUMA64_LOG)-tcg.log tcg
endif
	@echo "numa64-test passed"

# Five-level paging (K205): the BIOS loader switches LA57 on when the
# CPU has it, and the kernel makes its tables the same shape. This
# host's CPUs have no LA57, so emulated (TCG) on QEMU's "max" CPU, which
# has: two CPUs (the second starts through the trampoline, which must
# set LA57 too), the whole boot as smp64-test checks it, and a page at
# an address only five levels reach. The ordinary boot, on QEMU's
# default CPU, says four. Then the same by UEFI: its loader leaves long
# mode for a moment to switch LA57 on (TheBootloader's uefi/la57.h).
LA57_64_LOG = $(BUILD_DIR)/la57-64
la57-64-test: iso64 | smp64-test
	@echo "Booting the 64-bit kernel on a CPU with five-level paging (serial log: $(LA57_64_LOG).log)..."
	@TAAJ_ACCEL=tcg TAAJ_CPU=max SMP=2 FIRMWARE_SECONDS=180 $(KERNEL64_DIR)/scripts/qemu-boot.sh $(ISO64_IMG) $(LA57_64_LOG).log 120
	@SMP=2 SCREEN_MAX_INK=700 $(KERNEL64_DIR)/scripts/check-boot.sh $(LA57_64_LOG).log BIOS > $(LA57_64_LOG).out \
	    || { tail -5 $(LA57_64_LOG).out; echo "FAIL: the five-level boot (all of it in $(LA57_64_LOG).out)"; exit 1; }
	@# No check of the BIOS loader's own "[longmode] five-level paging
	@# (LA57)": it is written on the screen only, not the serial port
	@# (arch-k205's first night test, 2026-12-06, failed on it with the
	@# boot fine). The kernel's five-level tables below prove it: CR4.LA57
	@# can only be set with paging off, so only the loader can have.
	@grep -aq '^\[memory\] page tables of 5 levels (X86_64La57)' $(LA57_64_LOG).log \
	    || { echo "FAIL: the kernel did not make five-level tables"; exit 1; }
	@grep -aq '^\[selftest\] paging: five levels - a page at 0xff00000000000000 mapped' $(LA57_64_LOG).log \
	    || { echo "FAIL: no page at an address only five levels reach"; exit 1; }
	@grep -aq '^\[smp\] 2 CPUs awake' $(LA57_64_LOG).log \
	    || { echo "FAIL: the second CPU did not start with five levels"; exit 1; }
	@grep -aq '^\[memory\] page tables of 4 levels (X86_64)' $(SMP64_LOG)-2.log \
	    || { echo "FAIL: the ordinary boot (smp64-test's, 2 CPUs) did not say four levels"; exit 1; }
ifeq ($(HAVE_CLANG),yes)
	@echo "Booting it by UEFI, whose loader leaves long mode to switch five levels on (serial log: $(LA57_64_LOG)-uefi.log)..."
	@TAAJ_ACCEL=tcg TAAJ_CPU=max SMP=2 FIRMWARE_SECONDS=300 QEMU_ARGS="-bios $(OVMF)" $(KERNEL64_DIR)/scripts/qemu-boot.sh $(ISO64_IMG) $(LA57_64_LOG)-uefi.log 120
	@SMP=2 SCREEN_MAX_INK=700 $(KERNEL64_DIR)/scripts/check-boot.sh $(LA57_64_LOG)-uefi.log UEFI > $(LA57_64_LOG)-uefi.out \
	    || { tail -5 $(LA57_64_LOG)-uefi.out; echo "FAIL: the five-level UEFI boot (all of it in $(LA57_64_LOG)-uefi.out)"; exit 1; }
	@grep -aq '^  five-level paging (LA57)' $(LA57_64_LOG)-uefi.log \
	    || { echo "FAIL: the UEFI loader did not switch five-level paging on"; exit 1; }
	@grep -aq '^\[memory\] page tables of 5 levels (X86_64La57)' $(LA57_64_LOG)-uefi.log \
	    || { echo "FAIL: after the UEFI loader, the kernel did not make five-level tables"; exit 1; }
	@grep -aq '^\[selftest\] paging: five levels - a page at 0xff00000000000000 mapped' $(LA57_64_LOG)-uefi.log \
	    || { echo "FAIL: after the UEFI loader, no page at an address only five levels reach"; exit 1; }
	@grep -aq '^\[smp\] 2 CPUs awake' $(LA57_64_LOG)-uefi.log \
	    || { echo "FAIL: after the UEFI loader, the second CPU did not start with five levels"; exit 1; }
endif
	@echo "la57-64-test passed"

# A kernel made too big on purpose: 3 MiB of ballast (kernel64's main.rs)
# put its end near 7 MiB - well above 2 MiB, where the BIOS loader used
# to refuse it, and below 8 MiB, where OVMF keeps memory the UEFI loader
# cannot place it in. Booted both
# ways, it checks every byte of the ballast. The BIOS image also carries
# a ramdisk, which for a 64-bit kernel must now land above the kernel -
# at 3 MiB, where the kernel's file was staged - and not at 2 MiB,
# through the middle of it.
BIG64_DIR = $(BUILD_DIR)/big64
BIG64_ISO = $(BUILD_DIR)/big64.iso
BIG64_ELF = $(KERNEL64_DIR)/target/big-image/x86_64-unknown-none/release/kernel64
BIG64_LOG = $(BUILD_DIR)/big64
BIG64_SAID = \[test\] big image: the kernel ends at 0x[0-9a-f]+, above 3 MiB; 1024 KiB of it at 0x[0-9a-f]+-0x[0-9a-f]+ is byte for byte what was built
big64-test: build-bootloader user64 uefi-loader mkiso
	@echo "Building a kernel that ends above 2 MiB..."
	cd $(KERNEL64_DIR) && cargo build --release --quiet --features big-image --target-dir target/big-image
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL64_DIR)/target/big-image/x86_64-unknown-none/release/kernel64
	rm -rf $(BIG64_DIR)
	mkdir -p $(BIG64_DIR)/kernel
	cp $(STAGE1_BIN) $(STAGE2_BIN) $(BIG64_DIR)/
	$(KERNEL_STRIP) $(BIG64_ELF) $(BIG64_DIR)/kernel/kernel.elf
	$(KERNEL_SIGN) sign $(KERNEL_KEY) $(BIG64_DIR)/kernel/kernel.elf
	mv $(BIG64_DIR)/kernel/kernel.elf.sig $(BIG64_SIG)
	head -c 8192 /dev/urandom > $(BIG64_DIR)/RAMDISK.MDR
ifeq ($(HAVE_CLANG),yes)
	$(MKFS_FAT) -C -n TAAJESP $(BIG64_DIR)/efiboot.img $(ESP64_KIB) >/dev/null
	TZ=UTC0 mmd -i $(BIG64_DIR)/efiboot.img ::/EFI ::/EFI/BOOT ::/kernel
	TZ=UTC0 mcopy -i $(BIG64_DIR)/efiboot.img $(UEFI_EFI) ::/EFI/BOOT/BOOTX64.EFI
	TZ=UTC0 mcopy -i $(BIG64_DIR)/efiboot.img $(BIG64_DIR)/kernel/kernel.elf ::/kernel/kernel.elf
	TZ=UTC0 mcopy -i $(BIG64_DIR)/efiboot.img $(BIG64_SIG) ::/kernel/kernel.elf.sig
	$(MKISO) -b stage1.bin -e efiboot.img -o $(BIG64_ISO) $(BIG64_DIR)
else
	$(MKISO) -b stage1.bin -o $(BIG64_ISO) $(BIG64_DIR)
endif
	@echo "Booting it via BIOS (serial log: $(BIG64_LOG)-bios.log)..."
	@$(KERNEL64_DIR)/scripts/qemu-boot.sh $(BIG64_ISO) $(BIG64_LOG)-bios.log 40
	@grep -qE "$(BIG64_SAID)" $(BIG64_LOG)-bios.log \
	    || { tail -5 $(BIG64_LOG)-bios.log; echo "FAIL: BIOS: the big kernel did not boot, or was not loaded whole"; exit 1; }
	@# Since K130 the ramdisk goes on the page after the kernel's end -
	@# not at 3 MiB, where the whole kernel file used to be staged.
	@addr=$$(grep -ao 'ramdisk *0x2000 bytes at 0x[0-9a-f]*' $(BIG64_LOG)-bios.log | awk '{print $$NF}'); \
	    [ -n "$$addr" ] && [ $$(($$addr)) -ge $$((0x600000)) ] \
	    || { grep -a "ramdisk" $(BIG64_LOG)-bios.log; echo "FAIL: BIOS: the ramdisk is not after the big kernel (near 7 MiB)"; exit 1; }
	@! grep -q "FAILED\|PANIC\|EXCEPTION" $(BIG64_LOG)-bios.log || { echo "FAIL: BIOS: the big kernel reported a failure"; exit 1; }
ifeq ($(HAVE_CLANG),yes)
	@echo "Booting it via UEFI (serial log: $(BIG64_LOG)-uefi.log)..."
	@QEMU_ARGS="-bios $(OVMF)" $(KERNEL64_DIR)/scripts/qemu-boot.sh $(BIG64_ISO) $(BIG64_LOG)-uefi.log 40
	@grep -qE "$(BIG64_SAID)" $(BIG64_LOG)-uefi.log \
	    || { tail -5 $(BIG64_LOG)-uefi.log; echo "FAIL: UEFI: the big kernel did not boot, or was not loaded whole"; exit 1; }
	@! grep -q "FAILED\|PANIC\|EXCEPTION" $(BIG64_LOG)-uefi.log || { echo "FAIL: UEFI: the big kernel reported a failure"; exit 1; }
endif
	@echo "big64-test passed"

# Unit tests of the kernel's pure logic (frames, page tables, heap,
# locks), compiled for and run on this machine rather than in a VM.
HOST_TRIPLE = $(shell PATH="$(PATH)" rustc -vV | sed -n 's/^host: //p')

# How much of each crate's code its host tests run, and a floor per crate
# that may only rise (J96, journal entry 137): tools/coverage-floor. In
# make test64: about 20 s, its own build in build/coverage.
# input's tests read the kana method's words ($(IPADIC_WORDS)).
coverage: $(IPADIC_WORDS)
	@python3 tools/coverage.py

coverage-raise: $(IPADIC_WORDS)
	@python3 tools/coverage.py --raise

# Every unsafe block, impl and public unsafe fn says why it is sound
# (K112): clippy's two lints for it, as errors, over every crate and CPU.
# The kernel embeds the user programs (programs.rs), so linting it needs
# them built - in a fresh tree too, not only inside test64 (entry 135).
# The protocols (K151, K154, K155): tools/idl writes each idl/NAME.idl
# out as Rust (protocols/), C (protocols/include/taaj/) and a page
# (docs/protocols/), and keeps the released layouts in idl/abi.lock.
IDL_TOOL = tools/idl/target/release/idl
.PHONY: idl idl-check
idl:
	cd tools/idl && cargo build --release -q
	$(IDL_TOOL) generate .
# What is written out is what idl/ says, no released layout changed under
# its version, and every C header compiles.
# No program says where it was built (privacy-paths-1): the builder's
# home directory and this tree's place are in none of the kernel, the
# Rust programs, libc.a, libc.so or the C programs built with them
# (tools/rustc-remap.sh takes them out; tools/paths-check.sh checks).
# Nor libc++.a and the C++ programs linked with it (cxx-paths-1:
# tools/build-cxx.sh maps its sources' paths as rustc-remap.sh does).
.PHONY: paths-check
paths-check: kernel64 user64 libc64 libc-shared64 cprogs64 cxx64
	@tools/paths-check.sh $(KERNEL64_ELF) $(USER_BIN) $(LIBC_A) $(C_BIN)/libc.so $(C_BIN)/chello $(CXX_X86_DIR)/libc++.a $(CXX_X86_DIR)/bin

# The same on AArch64's (K168): its kernel, Rust programs, libc.a and a
# C program built with it.
.PHONY: aarch64-paths-check
aarch64-paths-check: kernel-aarch64 user-aarch64 cprogs-aarch64 cxx-aarch64
	@tools/paths-check.sh $(KERNEL_A64_ELF) $(A64_USER_BIN) $(C_A64_BIN)/libc.a $(C_A64_BIN)/chello $(CXX_A64_DIR)/libc++.a $(CXX_A64_DIR)/bin

# tools/on-aarch64.sh, which runs a PC boot test's script unchanged on
# AArch64 (K168), checked without a boot.
.PHONY: on-aarch64-check
on-aarch64-check:
	@mkdir -p $(BUILD_DIR)
	@sh tools/on-aarch64-check.sh $(BUILD_DIR)/on-aarch64-check

idl-check:
	cd tools/idl && cargo build --release -q
	$(IDL_TOOL) check .
	@for h in protocols/include/taaj/*.h; do printf '#include <taaj/%s>\nint main(void) { return 0; }\n' "$$(basename $$h)" | cc -x c -fsyntax-only -Wall -Werror -Iprotocols/include - || exit 1; done
	@echo "idl-check: every protocol is what idl/ says, no released layout changed under its version, and the C headers compile"

# user-riscv64 and cprogs-riscv64 too: the RISC-V kernel it lints takes those programs in with
# include_bytes!, and a tree that never built them stopped ready-check
# ("couldn't read .../riscv64gc-unknown-none-elf/release/hello": night-b2's
# night test, 2026-12-12).
unsafe-check: user64 user-aarch64 user-riscv64 cprogs-riscv64
	@USER_A64_BINS="$(USER_A64_BINS)" SYSTEM_PATH="$(SYSTEM_PATH)" sh tools/unsafe-check.sh

# The host tests under Miri, every crate with unsafe in it (K187): a
# nightly job - minutes to an hour - not part of test64.
miri:
	@sh tools/miri-check.sh

# The parsers of untrusted input fuzzed on the host (K189): every target
# in fuzz/ for FUZZ_SECONDS each (tools/fuzz.sh says what it found). Not
# part of make test64: it finds new inputs, and a crash it finds becomes
# a host test beside the parser's others.
FUZZ_SECONDS ?= 60
.PHONY: fuzz
fuzz:
	tools/fuzz.sh run $(FUZZ_SECONDS)

# J47: the everyday tools, built for the host from the same files, held
# to GNU's - the same output and exit status for the same command on the
# same input (diff: as short an edit as GNU's, and `patch` takes it).
TOOLS_HOST = $(BUILD_DIR)/tools-host
tools-check libc-test: PATH := $(SYSTEM_PATH)
tools-check:
	@mkdir -p $(TOOLS_HOST)
	@for tool in $(C_TOOLS); do \
	    clang -std=c11 -D_POSIX_C_SOURCE=200809L -Wall -Wextra -Werror -O1 -fsanitize=address,undefined \
	        libc/programs/$$tool.c -o $(TOOLS_HOST)/$$tool || exit 1; \
	done
	@sh tools/tools-check.sh $(TOOLS_HOST)

# K163: byte order. Every crate tested on the host is tested again as a
# big-endian CPU - s390x, under Miri, the Rust interpreter, which needs
# no cross compiler and no emulator - so a field read in the CPU's own
# order where a format says little-endian fails here, not on the first
# big-endian port. Miri's own checks (stacked borrows, validity) are
# off: only the byte order is asked about, and they would make it ten
# times slower. Where a crate's tests build big volumes (taajfs, the
# disk store) or check thousands of vectors (crypto), the modules where
# the bytes are: format, partition and cache; the protocol and stores in
# memory; the standards' examples. Each crate is a part of its own, so
# `make -j` runs them at once; nvme's, the longest, about 4 minutes.
# Without a nightly Rust with Miri (`rustup +nightly component add
# miri`) it says so and passes.
BIGENDIAN_TARGET = s390x-unknown-linux-gnu
BIGENDIAN_MIRI   = MIRIFLAGS="-Zmiri-disable-stacked-borrows -Zmiri-disable-validation" cargo +nightly miri test --target $(BIGENDIAN_TARGET) -q
BIGENDIAN_WHOLE  = kernel/abi net http cookies gitwire virtio ahci e1000 nvme sdhci usb bluetooth registry syslog acpi heap input hid console gfx gui script
BIGENDIAN_PARTS  = $(addprefix bigendian-,$(notdir $(BIGENDIAN_WHOLE)) taajfs fileserver crypto aml)
HAVE_MIRI       := $(shell cargo +nightly miri --version >/dev/null 2>&1 && echo yes)
.PHONY: bigendian-test $(BIGENDIAN_PARTS)
bigendian-test: $(BIGENDIAN_PARTS)
ifeq ($(HAVE_MIRI),yes)
	@echo "bigendian-test passed: every crate's tests as s390x"
else
	@echo "bigendian-test: skipped - no nightly Rust with Miri here"
endif
ifeq ($(HAVE_MIRI),yes)
$(addprefix bigendian-,$(notdir $(BIGENDIAN_WHOLE))): bigendian-%:
	@cd $(filter %/$*,$(BIGENDIAN_WHOLE)) $(filter $*,$(BIGENDIAN_WHOLE)) && $(BIGENDIAN_MIRI)
bigendian-taajfs:
	@cd taajfs && $(BIGENDIAN_MIRI) -- format:: partition:: cache::
bigendian-fileserver:
	@cd fileserver && $(BIGENDIAN_MIRI) -- --skip disk::
bigendian-crypto:
	@cd crypto && $(BIGENDIAN_MIRI) -- the_standards_examples aes:: scalar25519:: ct::
# AML's byte code read big-endian too; QEMU's whole DSDTs left to the
# host's run (each is thousands of operations: minutes under Miri).
bigendian-aml:
	@cd aml && $(BIGENDIAN_MIRI) -- --skip qemus_
else
$(BIGENDIAN_PARTS):
	@true
endif

kernel64-test: $(CRYPTO_C_DIR)/host/libtaaj_audited.a $(IPADIC_WORDS)
	cd $(KERNEL64_DIR) && cargo test --lib --target $(HOST_TRIPLE)
	@# check-boot.sh's comparison of the first and the last `ps`, on
	@# made-up tables: each known difference alone and together, and a
	@# leak beside them still caught (checkboot-leftovers-1).
	sh $(KERNEL64_DIR)/scripts/ps-leftovers-test.sh
	cd kernel/abi && cargo test
	cd input && cargo test
	cd lineedit && cargo test
	cd console && cargo test
	cd script && cargo test
	cd pattern && cargo test
	cd heap && cargo test
	cd fileserver && cargo test
	cd registry && cargo test
	cd taajfs && cargo test
	cd virtio && cargo test
	cd ahci && cargo test
	cd nvme && cargo test
	cd sdhci && cargo test
	cd acpi && cargo test
	cd e1000 && cargo test
	cd igb && cargo test
	cd hid && cargo test
	cd rtl8168 && cargo test
	cd hda && cargo test
	cd vsound && cargo test
	cd swapkeep && cargo test
	cd usb && cargo test
	cd bluetooth && cargo test
	cd devices && cargo test
	cd bochs && cargo test
	cd edid && cargo test
	cd aml && cargo test
	cd servicefile && cargo test
	cd protocols && cargo test
	cd ring && cargo test --release
	cd net && cargo test
	@# Multicast DNS and DNS-SD, and IPP with PWG Raster (mdns-1).
	cd mdns && cargo test
	cd ipp && cargo test
	cd http && cargo test --features c
	cd cookies && cargo test
	cd backup && cargo test --release
	cd gitwire && cargo test
	cd mail && cargo test
	cd vcard && cargo test
	cd gdbremote && cargo test
	cd wifi && cargo test
	cd wireguard && cargo test --release
	cd tls && cargo test --features audited,c
	cd ssh && cargo test --release --features audited
	cd pkg && cargo test --features audited
	@# The translations (K307): intl's reader, the tool, the catalogues.
	$(MAKE) --no-print-directory i18n-host-test
	cd keyring && cargo test --features audited
	cd users && cargo test
	cd install && cargo test
	cd tools/pkgtool && cargo test
	cd tools/mkiso && cargo test
	cd syslog && cargo test
	cd crypto && cargo test --release --features c,audited
	cd crypto && TAAJ_CRYPTO_HW=portable cargo test --release --features c,audited --test vectors --test differential
	cd gfx && cargo test
	cd ttf && cargo test --features c
	cd image && cargo test --release --features c
	@# The PDF renderer and viewer's logic (pdf-1), overflow checked.
	cd pdf && cargo test
	@# --features c: gui::ui, libtaajui's core and its C names (k275-capi-1).
	cd gui && cargo test --features c
	cd racecheck && cargo test
	cd speech && cargo test --release
	@# gl in debug, overflow checked: --release hid an overflow (gl-2, bug 1).
	cd gl && cargo test
	cd html && cargo test
	cd flac && cargo test --release
	@# Opus (K238): the RFC 8251 vectors too if OPUS_VECTORS names them
	@# (tools/opus-vectors.sh fetches them once and says where).
	cd opus && cargo test --release
	@# Vorbis (K238, k238-3): 16 files from libvorbisenc, matched against
	@# libvorbis's own decoding (vorbis/tools/vorbis-fixtures.py made them).
	cd vorbis && cargo test --release
	@# MP3 (K238, k238-3): 17 files from LAME, matched against libmpg123's
	@# decoding (mp3/tools/mp3-fixtures.py made them).
	cd mp3 && cargo test --release
	@# AAC-LC (K238, aac-1): step 1, ADTS to dequantized spectra - the codebooks'
	@# shape, frames made bit by bit read back, cut/changed/made-up frames never a panic.
	cd aac && cargo test --release
	@# MIDI (K242, midi-1): files made byte by byte in the tests, every cut
	@# and changed byte of one, and garbage - refused or played, never a panic.
	cd midi && cargo test --release
	@# The input methods' dictionary (K234) and its generator.
	cd imedict && cargo test
	cd tools/mkimedict && cargo test
	cd tools/mkimewords && cargo test
	@# TPM 2.0 sealing (K182): against swtpm if the host has it.
	cd tpm2 && cargo test
	cd wav && cargo test
	$(MAKE) libc-test

# Constant time, checked (K179). crypto-ct-test: the conditional branches
# in the crypto crate's secret-handling functions, compiled for both
# CPUs, against the reviewed counts (crypto/tools/branches.txt) - a new
# branch fails until someone reads it. Part of test64. (Wiping is checked
# by crypto's host tests, tests/wiping.rs, in kernel64-test.)
.PHONY: crypto-ct-test crypto-timing
crypto-ct-test:
	@python3 -I crypto/tools/branches.py
	@echo "crypto-ct-test passed"
# The timing half, dudect's method: statistical and slow, so not part of
# test64. CT_SECONDS for each function (default 2).
CT_SECONDS ?= 2
crypto-timing: $(CRYPTO_C_DIR)/host/libtaaj_audited.a
	cd crypto && cargo run --release --quiet --features audited --example constant_time -- $(CT_SECONDS)

# The C library's string functions, compiled for this machine and
# tested here. They are one file that asks the system for nothing, so
# it is given to rustc on its own: libc as a whole is built only for
# TheTaaJ.
#
# And its printf: format.c compiled for this machine with its functions
# renamed, and compared format by format with this machine's own
# snprintf - with the sanitizers watching for a byte written outside a
# buffer or arithmetic that C does not define.
#
# And its streams: stdio.c compiled for this machine as it is, and then
# every name in the object file changed by objcopy (libc/c/host_names:
# fopen to taaj_fopen, read to taaj_read), so that it sits in one
# program with this machine's stdio and its system calls are the
# test's own, which count and can be made to fail.
#
# And ctype.c, stdlib.c and inet.c the same way: every answer compared
# with this machine's own.
#
# And math.c: every name it defines, and ldexp, which it calls, renamed
# taaj_..., and its answers compared bit for bit with glibc's for
# millions of numbers (math_test.c). And scan.c's sscanf, with glibc's
# beside it (scan_test.c).
HOST_CFLAGS    = -std=c11 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined -fno-sanitize-recover=undefined
FORMAT_RENAMED = -Dvsnprintf=taaj_vsnprintf -Dsnprintf=taaj_snprintf -Dvsprintf=taaj_vsprintf -Dsprintf=taaj_sprintf \
                 -Dvasprintf=taaj_vasprintf -Dasprintf=taaj_asprintf
# What unix.c defines, renamed taaj_NAME for its test on the host (its
# calls to malloc, fprintf and the rest go to the host's).
UNIX_NAMES = __errno_location basename dirname getopt getopt_long getopt_long_only getloadavg sendmsg recvmsg scandir alphasort optarg optind opterr optopt environ getenv setenv unsetenv putenv \
             fnmatch glob globfree popen pclose errno posix_openpt grantpt unlockpt mkfifo
# wide.c's functions, renamed for the host (wide_test.c).
WIDE_RENAMED = $(foreach f,swprintf vswprintf fwprintf vfwprintf wprintf vwprintf wcscoll wcsxfrm wcstol wcstoul wcstoll \
                 wcstoull wcstod wcstof wcstold fgetwc getwc getwchar fputwc putwc putwchar ungetwc fgetws fputws fwide,-D$(f)=taaj_$(f))
libc-test:
	@mkdir -p $(LIBC_DIR)/target
	rustc --edition 2021 --test $(LIBC_DIR)/src/string.rs -o $(LIBC_DIR)/target/string-test
	$(LIBC_DIR)/target/string-test
	rustc --edition 2021 --test $(LIBC_DIR)/src/errno.rs -o $(LIBC_DIR)/target/errno-test
	$(LIBC_DIR)/target/errno-test
	@# What a call that waits does after a signal's handler (eintr-1).
	rustc --edition 2021 --test $(LIBC_DIR)/src/interrupt.rs -o $(LIBC_DIR)/target/interrupt-test
	$(LIBC_DIR)/target/interrupt-test
	rustc --edition 2021 --test $(LIBC_DIR)/src/number.rs -o $(LIBC_DIR)/target/number-test
	$(LIBC_DIR)/target/number-test
	rustc --edition 2021 --test $(LIBC_DIR)/src/words.rs -o $(LIBC_DIR)/target/words-test
	$(LIBC_DIR)/target/words-test
	@# Where a command is found - the shell's order, root, /bin, /system/bin
	@# (lineedit's COMMAND_DIRECTORIES, read from its source) - and a
	@# package's program's names cut to its starter's (j99-system-2).
	rustc --edition 2021 --test $(LIBC_DIR)/src/command.rs -o $(LIBC_DIR)/target/command-test
	$(LIBC_DIR)/target/command-test
	rustc --edition 2021 --test $(LIBC_DIR)/src/sh.rs -o $(LIBC_DIR)/target/sh-test
	$(LIBC_DIR)/target/sh-test
	rustc --edition 2021 --test $(LIBC_DIR)/src/imaged.rs -o $(LIBC_DIR)/target/imaged-test
	$(LIBC_DIR)/target/imaged-test
	rustc --edition 2021 --test $(LIBC_DIR)/src/named.rs -o $(LIBC_DIR)/target/named-test
	$(LIBC_DIR)/target/named-test
	@# The file mode mask and the children's time (J122).
	rustc --edition 2021 --test $(LIBC_DIR)/src/mask.rs -o $(LIBC_DIR)/target/mask-test
	$(LIBC_DIR)/target/mask-test
	@# A window's file choice, one at a time (k275-chooser-1).
	rustc --edition 2021 --test $(LIBC_DIR)/src/choice.rs -o $(LIBC_DIR)/target/choice-test
	$(LIBC_DIR)/target/choice-test
	@# dlsym's and dladdr's reading of the objects' symbol tables (shlib-7).
	rustc --edition 2021 --test $(LIBC_DIR)/src/symbols.rs -o $(LIBC_DIR)/target/symbols-test
	$(LIBC_DIR)/target/symbols-test
	@# The dlopen lock, its flags, records reserved before a map (shlib-8).
	rustc --edition 2021 --test $(LIBC_DIR)/src/loaded.rs -o $(LIBC_DIR)/target/loaded-test
	$(LIBC_DIR)/target/loaded-test
	rustc --edition 2021 --test user/src/bin/imaged/plan.rs -o $(LIBC_DIR)/target/imaged-plan-test
	$(LIBC_DIR)/target/imaged-plan-test
	@# Linking ahead of time (shlib-2): programs and libraries built by
	@# this host's clang and ld.lld for both CPUs, linked, and on an
	@# x86_64 host run. Its cost: imaged-link-test --ignored --nocapture.
	rustc --edition 2021 -O --test user/src/bin/imaged/link.rs -o $(LIBC_DIR)/target/imaged-link-test
	$(LIBC_DIR)/target/imaged-link-test
	@# killpg and kill(-group) (k261-macros-1), cut out of signal.c.
	sh tools/killpg-host-test.sh $(LIBC_DIR)/c/signal.c $(LIBC_DIR)/target/host/killpg
	@# The images imaged keeps (shlib-2): by content, bounded, oldest out.
	rustc --edition 2021 --test user/src/bin/imaged/cache.rs -o $(LIBC_DIR)/target/imaged-cache-test
	$(LIBC_DIR)/target/imaged-cache-test
	@# Which pages of an image are a library's own, shared (spawn-5).
	rustc --edition 2021 -O --test user/src/bin/imaged/share.rs -o $(LIBC_DIR)/target/imaged-share-test
	$(LIBC_DIR)/target/imaged-share-test
	@# The futex lock and Mutex every program's heap and libc's tables
	@# use: a try_lock that finds it held leaves it held (trylock-fix-1).
	rustc --edition 2021 --test user/src/sync.rs -o $(LIBC_DIR)/target/sync-test
	$(LIBC_DIR)/target/sync-test
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(LIBC_DIR)/target/host
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include $(FORMAT_RENAMED) \
	    -c $(LIBC_DIR)/c/format.c -o $(LIBC_DIR)/target/host/format.o
	clang $(HOST_CFLAGS) -Wno-format -c $(LIBC_DIR)/c/format_test.c -o $(LIBC_DIR)/target/host/format_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/format.o $(LIBC_DIR)/target/host/format_test.o \
	    -o $(LIBC_DIR)/target/host/format-test
	$(LIBC_DIR)/target/host/format-test
	@# And again with the 128-bit numbers as two 64-bit halves (u128.h), as
	@# tcc builds it: the same answers.
	clang $(HOST_CFLAGS) -DTAAJ_NO_INT128 -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include $(FORMAT_RENAMED) \
	    -c $(LIBC_DIR)/c/format.c -o $(LIBC_DIR)/target/host/format_halves.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/format_halves.o $(LIBC_DIR)/target/host/format_test.o \
	    -o $(LIBC_DIR)/target/host/format-halves-test
	$(LIBC_DIR)/target/host/format-halves-test
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include \
	    -c $(LIBC_DIR)/c/format.c -o $(LIBC_DIR)/target/host/stdio_format.o
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include \
	    -c $(LIBC_DIR)/c/stdio.c -o $(LIBC_DIR)/target/host/stdio.o
	objcopy --redefine-syms=$(LIBC_DIR)/c/host_names $(LIBC_DIR)/target/host/stdio_format.o
	objcopy --redefine-syms=$(LIBC_DIR)/c/host_names $(LIBC_DIR)/target/host/stdio.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/stdio_test.c -o $(LIBC_DIR)/target/host/stdio_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/stdio.o $(LIBC_DIR)/target/host/stdio_format.o \
	    $(LIBC_DIR)/target/host/stdio_test.o -o $(LIBC_DIR)/target/host/stdio-test
	$(LIBC_DIR)/target/host/stdio-test
	@for part in ctype stdlib; do \
	    clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include \
	        -c $(LIBC_DIR)/c/$$part.c -o $(LIBC_DIR)/target/host/$$part.o || exit 1; \
	    objcopy --redefine-syms=$(LIBC_DIR)/c/host_names $(LIBC_DIR)/target/host/$$part.o || exit 1; \
	done
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/stdlib_test.c -o $(LIBC_DIR)/target/host/stdlib_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/ctype.o $(LIBC_DIR)/target/host/stdlib.o \
	    $(LIBC_DIR)/target/host/stdlib_test.o -o $(LIBC_DIR)/target/host/stdlib-test
	$(LIBC_DIR)/target/host/stdlib-test
	@# notes' suggested file names, each one the chooser takes (k275-chooser-1).
	clang $(HOST_CFLAGS) $(TAAJUI_DIR)/c/notes_name_test.c -o $(LIBC_DIR)/target/host/notes-name-test
	$(LIBC_DIR)/target/host/notes-name-test
	@# J40: the wide printf family against the host's, in its UTF-8 locale.
	clang $(HOST_CFLAGS) -D_POSIX_C_SOURCE=200809L $(WIDE_RENAMED) -c $(LIBC_DIR)/c/wide.c -o $(LIBC_DIR)/target/host/wide.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/wide_test.c -o $(LIBC_DIR)/target/host/wide_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/wide.o $(LIBC_DIR)/target/host/wide_test.o \
	    -o $(LIBC_DIR)/target/host/wide-test
	$(LIBC_DIR)/target/host/wide-test
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include \
	    -c $(LIBC_DIR)/c/unix.c -o $(LIBC_DIR)/target/host/unix.o
	@# access is the host's, wrapped to put its errno where unix.c reads it.
	objcopy $(foreach name,$(UNIX_NAMES),--redefine-sym $(name)=taaj_$(name)) --redefine-sym access=unix_test_access \
	    $(LIBC_DIR)/target/host/unix.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/unix_test.c -o $(LIBC_DIR)/target/host/unix_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/unix.o $(LIBC_DIR)/target/host/unix_test.o \
	    -o $(LIBC_DIR)/target/host/unix-test
	@# setenv never frees an entry it replaces (a string getenv gave out
	@# stays good, as in glibc): leaks by design, so not looked for.
	ASAN_OPTIONS=detect_leaks=0 $(LIBC_DIR)/target/host/unix-test
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include \
	    -c $(LIBC_DIR)/c/inet.c -o $(LIBC_DIR)/target/host/inet.o
	objcopy --redefine-syms=$(LIBC_DIR)/c/host_names $(LIBC_DIR)/target/host/inet.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/inet_test.c -o $(LIBC_DIR)/target/host/inet_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/inet.o $(LIBC_DIR)/target/host/inet_test.o \
	    -o $(LIBC_DIR)/target/host/inet-test
	$(LIBC_DIR)/target/host/inet-test
	@# shlib-11: libc.so's own memcpy family (libc/c/mem.c) against the host's.
	clang $(HOST_CFLAGS) -ffreestanding -fno-builtin -c $(LIBC_DIR)/c/mem.c -o $(LIBC_DIR)/target/host/mem.o
	objcopy $(foreach name,memcpy memmove memset memcmp bcmp strlen,--redefine-sym $(name)=taaj_$(name)) $(LIBC_DIR)/target/host/mem.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/mem_test.c -o $(LIBC_DIR)/target/host/mem_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/mem.o $(LIBC_DIR)/target/host/mem_test.o \
	    -o $(LIBC_DIR)/target/host/mem-test
	$(LIBC_DIR)/target/host/mem-test
	@# mem-fast-2: mmap.c's list of mappings and its index, its kernel
	@# calls and its lock the test's own (mmap_test.c says how).
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include -DTAAJ_MMAP_TEST \
	    -c $(LIBC_DIR)/c/mmap.c -o $(LIBC_DIR)/target/host/mmap.o
	objcopy $(foreach name,mmap munmap mprotect msync madvise posix_madvise __clear_cache,--redefine-sym $(name)=taaj_$(name)) \
	    --redefine-sym pthread_mutex_lock=test_mutex_lock --redefine-sym pthread_mutex_unlock=test_mutex_unlock \
	    --redefine-sym pthread_once=test_once $(LIBC_DIR)/target/host/mmap.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/mmap_test.c -o $(LIBC_DIR)/target/host/mmap_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/mmap.o $(LIBC_DIR)/target/host/mmap_test.o \
	    -o $(LIBC_DIR)/target/host/mmap-test
	$(LIBC_DIR)/target/host/mmap-test
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include \
	    -c $(LIBC_DIR)/c/math.c -o $(LIBC_DIR)/target/host/math.o
	{ $(LLVM_NM) --defined-only --extern-only -j $(LIBC_DIR)/target/host/math.o | grep -v '^__\(asan\|ubsan\|odr\)'; \
	  echo ldexp; echo ldexpf; } | awk '{print $$1, "taaj_" $$1}' > $(LIBC_DIR)/target/host/math_names
	objcopy --redefine-syms=$(LIBC_DIR)/target/host/math_names $(LIBC_DIR)/target/host/math.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/math_test.c -o $(LIBC_DIR)/target/host/math_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/math.o $(LIBC_DIR)/target/host/math_test.o -lm \
	    -o $(LIBC_DIR)/target/host/math-test
	$(LIBC_DIR)/target/host/math-test
	@for part in math $(addprefix libm/,$(LIBM)); do \
	    clang $(HOST_CFLAGS) -ffp-contract=off -Wno-shift-op-parentheses -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include \
	        -c $(LIBC_DIR)/c/$$part.c -o $(LIBC_DIR)/target/host/libm-$$(basename $$part).o || exit 1; \
	done
	ld -r $(addprefix $(LIBC_DIR)/target/host/libm-,$(addsuffix .o,math $(LIBM))) -o $(LIBC_DIR)/target/host/libm-all.o
	$(LLVM_NM) --defined-only --extern-only -j $(LIBC_DIR)/target/host/libm-all.o | grep -v '^__\(asan\|ubsan\|odr\)' \
	    | awk '{print $$1, "taaj_" $$1}' > $(LIBC_DIR)/target/host/libm_names
	objcopy --redefine-syms=$(LIBC_DIR)/target/host/libm_names $(LIBC_DIR)/target/host/libm-all.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/libm_test.c -o $(LIBC_DIR)/target/host/libm_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/libm-all.o $(LIBC_DIR)/target/host/libm_test.o -lm \
	    -o $(LIBC_DIR)/target/host/libm-test
	$(LIBC_DIR)/target/host/libm-test
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include -Dsscanf=taaj_sscanf -Dvsscanf=taaj_vsscanf \
	    -Dfscanf=taaj_fscanf -Dvfscanf=taaj_vfscanf -Dscanf=taaj_scanf -Dvscanf=taaj_vscanf \
	    -c $(LIBC_DIR)/c/scan.c -o $(LIBC_DIR)/target/host/scan.o
	clang $(HOST_CFLAGS) -Wno-format -c $(LIBC_DIR)/c/scan_test.c -o $(LIBC_DIR)/target/host/scan_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/scan.o $(LIBC_DIR)/target/host/scan_test.o \
	    -o $(LIBC_DIR)/target/host/scan-test
	$(LIBC_DIR)/target/host/scan-test
	@# strtold (J33): float.c with every name it defines prefixed taaj_,
	@# against the host's strtold - glibc's long double is the x87's too.
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include \
	    -c $(LIBC_DIR)/c/float.c -o $(LIBC_DIR)/target/host/float.o
	$(LLVM_NM) --defined-only --extern-only -j $(LIBC_DIR)/target/host/float.o | grep -v '^__\(asan\|ubsan\|odr\)' \
	    | awk '{print $$1, "taaj_" $$1}' > $(LIBC_DIR)/target/host/float_names
	objcopy --redefine-syms=$(LIBC_DIR)/target/host/float_names $(LIBC_DIR)/target/host/float.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/float_test.c -o $(LIBC_DIR)/target/host/float_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/float.o $(LIBC_DIR)/target/host/float_test.o -lm \
	    -o $(LIBC_DIR)/target/host/float-test
	$(LIBC_DIR)/target/host/float-test
	clang $(HOST_CFLAGS) -DTAAJ_NO_INT128 -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include \
	    -c $(LIBC_DIR)/c/float.c -o $(LIBC_DIR)/target/host/float_halves.o
	objcopy --redefine-syms=$(LIBC_DIR)/target/host/float_names $(LIBC_DIR)/target/host/float_halves.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/float_halves.o $(LIBC_DIR)/target/host/float_test.o -lm \
	    -o $(LIBC_DIR)/target/host/float-halves-test
	$(LIBC_DIR)/target/host/float-halves-test
	@# K26: what TAAJ_CFLAGS and TAAJ_A64_CFLAGS compile has the stack
	@# protector (the guard read) and the probes (a 100 KB frame entered a
	@# page at a time) - clang drops -fstack-clash-protection without a
	@# word if it is not passed through -Xclang.
	@printf 'void use(char *);\nvoid big(void) { char frame[100000]; use(frame); }\n' > $(LIBC_DIR)/target/host/stack.c
	@clang $(TAAJ_CFLAGS) -S $(LIBC_DIR)/target/host/stack.c -o - | grep -q '__stack_chk_guard' \
	    || { echo "FAIL: TAAJ_CFLAGS: no stack protector"; exit 1; }
	@clang $(TAAJ_CFLAGS) -S $(LIBC_DIR)/target/host/stack.c -o - | grep -Eq 'subq[[:space:]]+\$$4096, %rsp' \
	    || { echo "FAIL: TAAJ_CFLAGS: no stack probes"; exit 1; }
	@clang $(TAAJ_A64_CFLAGS) -S $(LIBC_DIR)/target/host/stack.c -o - | grep -q '__stack_chk_guard' \
	    || { echo "FAIL: TAAJ_A64_CFLAGS: no stack protector"; exit 1; }
	@clang $(TAAJ_A64_CFLAGS) -S $(LIBC_DIR)/target/host/stack.c -o - | grep -Eq 'sub[[:space:]]+sp, sp, #1, lsl #12' \
	    || { echo "FAIL: TAAJ_A64_CFLAGS: no stack probes"; exit 1; }
	@echo "stack: the stack protector and the probes, in both CPUs' C"
	@# Complex multiplication and division (J86): complex_ops.c against
	@# compiler-rt's, the same algorithm - linked before libgcc, whose
	@# division is another.
	clang $(HOST_CFLAGS) -ffp-contract=off -c $(LIBC_DIR)/c/complex_ops.c -o $(LIBC_DIR)/target/host/complex_ops.o
	objcopy --redefine-sym __divsc3=taaj___divsc3 --redefine-sym __divdc3=taaj___divdc3 \
	    --redefine-sym __mulsc3=taaj___mulsc3 --redefine-sym __muldc3=taaj___muldc3 \
	    --redefine-sym __mulxc3=taaj___mulxc3 --redefine-sym __divxc3=taaj___divxc3 $(LIBC_DIR)/target/host/complex_ops.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/complex_test.c -o $(LIBC_DIR)/target/host/complex_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/complex_ops.o $(LIBC_DIR)/target/host/complex_test.o \
	    $$(clang -print-libgcc-file-name -rtlib=compiler-rt) -lm -o $(LIBC_DIR)/target/host/complex-test
	$(LIBC_DIR)/target/host/complex-test
	@# Time zones (J103): time.c with every name it defines prefixed
	@# taaj_, against glibc's localtime, mktime and tzset for the same TZ -
	@# TZ strings, and the host's zone files (/usr/share/zoneinfo).
	clang $(HOST_CFLAGS) -ffreestanding -nostdlibinc -isystem $(LIBC_DIR)/include '-DZONEINFO="/usr/share/zoneinfo"' \
	    -c $(LIBC_DIR)/c/time.c -o $(LIBC_DIR)/target/host/time.o
	$(LLVM_NM) --defined-only --extern-only -j $(LIBC_DIR)/target/host/time.o | grep -v '^__\(asan\|ubsan\|odr\)' \
	    | awk '{print $$1, "taaj_" $$1}' > $(LIBC_DIR)/target/host/time_names
	objcopy --redefine-syms=$(LIBC_DIR)/target/host/time_names --redefine-sym pthread_mutex_lock=time_test_lock \
	    --redefine-sym pthread_mutex_unlock=time_test_unlock $(LIBC_DIR)/target/host/time.o
	clang $(HOST_CFLAGS) -c $(LIBC_DIR)/c/time_test.c -o $(LIBC_DIR)/target/host/time_test.o
	clang -fsanitize=address,undefined $(LIBC_DIR)/target/host/time.o $(LIBC_DIR)/target/host/time_test.o \
	    -o $(LIBC_DIR)/target/host/time-test
	$(LIBC_DIR)/target/host/time-test
	@$(MAKE) --no-print-directory ld128-test
else
	@echo "Clang not found: the printf comparison and the stream tests are not run (sudo apt install clang lld)"
endif

# AArch64's long double functions (J106), on the host: libc/c/libm/ld128
# built with gcc -mlong-double-128 - long double then IEEE's 128-bit format,
# as on AArch64 - their names given a t_ (ld128_rename.map), and checked
# against GCC's libquadmath (libc/c/ld128_test.c). Skipped without them.
LD128_FILES = $(patsubst ld128/%,%,$(LIBM_LD128))
HAVE_QUADMATH := $(shell printf '\043include <quadmath.h>\nint main(void){return (int)sqrtq(4);}\n' | gcc -x c - -mlong-double-128 -lquadmath -o /dev/null 2>/dev/null && echo yes)
.PHONY: ld128-test
ld128-test:
ifeq ($(HAVE_QUADMATH),yes)
	@mkdir -p $(LIBC_DIR)/target/host/ld128
	@for f in $(LD128_FILES); do \
	    gcc -DTAAJ_LD128_HOST_TEST -mlong-double-128 -O2 -std=gnu11 -w -c $(LIBC_DIR)/c/libm/ld128/$$f.c -o $(LIBC_DIR)/target/host/ld128/$$f.o && \
	    objcopy --redefine-syms=$(LIBC_DIR)/c/ld128_rename.map $(LIBC_DIR)/target/host/ld128/$$f.o || exit 1; \
	done
	gcc -O2 -c $(LIBC_DIR)/c/ld128_test.c -o $(LIBC_DIR)/target/host/ld128/test.o
	gcc -no-pie $(LIBC_DIR)/target/host/ld128/*.o -lquadmath -lm -o $(LIBC_DIR)/target/host/ld128-test
	$(LIBC_DIR)/target/host/ld128-test
else
	@echo "ld128-test: skipped - gcc with -mlong-double-128 and libquadmath are needed"
endif

# One boot per deliberate fault: unmapped read, double fault, write to
# rodata, executing data, stack overflow. Each must be caught and named.
# Stage 2's C code on the host (K129): the ISO reader, the ELF loader and
# the long-mode page tables, run as 32-bit programs at stage 2's own
# addresses (bootloader/tests/harness.h) - on images made by the tests,
# and on this build's ISO and the kernel stage 2 loads from it. The
# compiler's warnings about stage 2's own files go to the log only.
STAGE2_TEST_LOG = $(BUILD_DIR)/stage2-test.log
# Built by the system's clang, as tools-check and libc-test are: stage 2's
# tests are 32-bit host programs, linked with clang's builtins for i386,
# and the host LLVM 23 first on PATH has no compiler-rt ("no such file
# ... i386-unknown-linux-gnu/libclang_rt.builtins.a", boot-4's night test,
# 2026-12-06, once the bootloader changed and the tests were relinked).
# Set for the sub-make only: a target-specific PATH would reach iso64 too.
stage2-test: iso64
	@PATH="$(SYSTEM_PATH)" $(MAKE) --no-print-directory -C $(BOOTLOADER_DIR) test ISO=$(abspath $(ISO64_IMG)) \
	    KERNEL=$(abspath $(ISO64_DIR)/kernel/kernel.elf) > $(STAGE2_TEST_LOG) 2>&1 \
	    || { grep -E "FAILED|error|checks," $(STAGE2_TEST_LOG); echo "FAIL: stage 2's host tests (log: $(STAGE2_TEST_LOG))"; exit 1; }
	@grep -E "^stage2 host tests:" $(STAGE2_TEST_LOG)
	@echo "stage2-test passed"

# One part per fault (journal entry 159): each is a kernel built with
# its own feature and a boot of its own, independent of the others, and
# one after another they were the second longest part of make test64
# (354 s). In parallel, make test64 runs them TEST_JOBS at a time.
# page-20: the page fault with 20 CPUs. fault64-test runs them all.
FAULT64_CASES = page page-20 double rodata nx stack thread-stack init smep smap
FAULT64_PARTS = $(FAULT64_CASES:%=fault64-%-test)
.PHONY: $(FAULT64_PARTS)
$(FAULT64_PARTS): fault64-%-test: build-bootloader user64 mkiso
	$(KERNEL64_DIR)/scripts/fault-test.sh $(STAGE1_BIN) $(STAGE2_BIN) $(BUILD_DIR) $*

fault64-test: $(FAULT64_PARTS)

# SMEP and SMAP on a PC, PAN on AArch64 (K84): with a CPU that has them,
# on, and the system runs as before (scripts/protect-test.sh); that they
# catch what they must is fault64-smep-test's and fault64-smap-test's.
PROTECT64_LOG = $(BUILD_DIR)/protect64.log
protect64-test: iso64 cprogs64 tfstool-rs aarch64-test-disk kernel-aarch64
	$(call make-test-disk,$(PROTECT64_LOG).disk)
	@cp $(A64_TEST_DISK) $(PROTECT64_LOG).a64.disk
	@$(KERNEL64_DIR)/scripts/protect-test.sh $(ISO64_IMG) $(PROTECT64_LOG).disk $(KERNEL_A64_IMAGE) $(PROTECT64_LOG).a64.disk $(PROTECT64_LOG)
	@echo "protect64-test passed"

# The crash record (K188): a kernel built to panic once, reset, and
# find its last words at the next boot, in the system log
# (scripts/crash-test.sh).
crash64-test: build-bootloader user64 cprogs64 tfstool-rs mkiso
	$(call make-test-disk,$(BUILD_DIR)/crash64.disk)
	@$(KERNEL64_DIR)/scripts/crash-test.sh $(STAGE1_BIN) $(STAGE2_BIN) $(BUILD_DIR)/crash64.disk $(BUILD_DIR)
	@echo "crash64-test passed"

# The watchdog (K223): a kernel built to hang a CPU once; another CPU
# finds it, writes where each was into the crash record, and q35's TCO
# timer resets the machine; the next boot finds the record
# (scripts/hang-test.sh).
.PHONY: hang64-test
hang64-test: build-bootloader user64 cprogs64 tfstool-rs mkiso
	$(call make-test-disk,$(BUILD_DIR)/hang64.disk)
	@$(KERNEL64_DIR)/scripts/hang-test.sh $(STAGE1_BIN) $(STAGE2_BIN) $(BUILD_DIR)/hang64.disk $(BUILD_DIR) $(CURDIR)/tools/fake-wdat.py
	@echo "hang64-test passed"

# The gdb stub (K198): a kernel built for gdb waits for it on COM2; gdb
# here reads its registers, stack and memory, stops it at a breakpoint
# and lets it go (scripts/gdb-test.sh).
gdb64-test: build-bootloader user64 mkiso
	@$(KERNEL64_DIR)/scripts/gdb-test.sh $(STAGE1_BIN) $(STAGE2_BIN) $(BUILD_DIR)
	@echo "gdb64-test passed"

# ---- AArch64 (Era 3) -------------------------------------------------
#
# The same kernel crate, built for a second architecture. There is no
# loader of TheTaaJ's own for it yet: QEMU's "virt" machine is given a
# flat image with the header AArch64 loaders look for, and loads it as a
# board's firmware would. The image is made from the ELF file by
# llvm-objcopy (the PC's objcopy does not know AArch64 files).
KERNEL_A64_TARGET = aarch64-unknown-none-softfloat
# The programs and libc: hard float (hardfloat-1); the kernel soft, as on
# the PC - it never touches the FP registers, so it need not save them
# on entry, only on a switch.
USER_A64_TARGET   = aarch64-unknown-none
KERNEL_A64_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_A64_TARGET)/release/kernel64
KERNEL_A64_IMAGE  = $(BUILD_DIR)/aarch64/Image
# A64_PAGES=16k or 64k (K161, k161-pagesize-2): every AArch64 target
# then builds and boots the kernel with that page size - its own build
# directory and image, the ones aarch64-test.sh's pages-16k/-64k boots
# make - so the whole system runs at 16 or 64 KiB pages:
#   make aarch64-keys-test A64_PAGES=16k
# The programs are the same files at any page size (entry 350: their
# segments 64 KiB apart). A cortex-a72 has no 16 KiB pages, so the
# boots run on QEMU's `max` CPU. Each test keeps its own memory size
# (a 64 KiB kernel boots in 512 MiB or less: k161-pagesize-2). PAGE_KIB
# tells the check scripts the page size their counts are in.
A64_PAGES =
ifneq ($(A64_PAGES),)
ifeq ($(filter 16k 64k,$(A64_PAGES)),)
$(error A64_PAGES is 16k or 64k, not $(A64_PAGES))
endif
KERNEL_A64_FEATURES = --features pages-$(A64_PAGES) --target-dir target/aarch64-pages-$(A64_PAGES)
KERNEL_A64_ELF    = $(KERNEL64_DIR)/target/aarch64-pages-$(A64_PAGES)/$(KERNEL_A64_TARGET)/release/kernel64
KERNEL_A64_IMAGE  = $(BUILD_DIR)/aarch64/Image-pages-$(A64_PAGES)
export CPU = max
export PAGE_KIB = $(patsubst %k,%,$(A64_PAGES))
endif
# How the Image is made from the ELF (kernel-aarch64), said once: the
# self-build's AArch64 driver runs the same (selfbuild-a64-1).
KERNEL_A64_IMAGE_FLAGS = -O binary
# llvm-objcopy, or the newest llvm-objcopy-NN: some systems install it
# only under a name with its version.
LLVM_OBJCOPY := $(shell command -v llvm-objcopy || ls /usr/bin/llvm-objcopy-* 2>/dev/null | sort -V | tail -1)
LLVM_NM      := $(shell command -v llvm-nm || ls /usr/bin/llvm-nm-* 2>/dev/null | sort -V | tail -1)
LLVM_AR      := $(shell command -v llvm-ar || ls /usr/bin/llvm-ar-* 2>/dev/null | sort -V | tail -1)
HAVE_A64     := $(shell command -v qemu-system-aarch64 >/dev/null && [ -n "$(LLVM_OBJCOPY)" ] && echo yes)

# The programs the AArch64 kernel embeds: the user/ crate again, for
# the other CPU. Named one by one, because a few programs are for the PC
# only (they use I/O ports) and would not compile.
USER_A64_BINS := $(filter-out kbd port gs,$(patsubst user/src/bin/%.rs,%,$(wildcard user/src/bin/*.rs)))

user-aarch64: $(CRYPTO_C_DIR)/aarch64/libtaaj_audited.a user-files-check
	cd user && $(USER_CARGO) build --release --target $(USER_A64_TARGET) $(addprefix --bin ,$(USER_A64_BINS))

# The C library and four C programs, for AArch64: the same sources and
# the same two halves as libc64 and cprogs64, with the other CPU's
# compiler flags. Nothing in the library is written for one CPU - the
# only code that is, the system call itself, is in the user library
# underneath it. Until AArch64 has a disk the programs are built into
# its kernel (the c-programs feature) and run by a self-test.
C_A64_BIN      = $(BUILD_DIR)/c-aarch64
LIBC_A64_RUST  = $(LIBC_DIR)/target/$(USER_A64_TARGET)/release/libc.a
C_A64_PROGRAMS = $(C_PROGRAMS)
# As TAAJ_CFLAGS. There is no red zone to switch off on this CPU; the
# floating-point and vector registers are saved per thread here too.
# -fno-ident: as TAAJ_CFLAGS (selfbuild-2-fix).
TAAJ_A64_CFLAGS  = --target=aarch64-unknown-none-elf -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding -fno-ident \
                   $(TAAJ_STACK_FLAGS) -fPIE \
                   -nostdlibinc -isystem $(LIBC_DIR)/include
# The linker would otherwise line segments up for 64 KiB pages, which
# some AArch64 systems use: 60 KiB of padding in every file. Instead the
# segments' addresses are 64 KiB apart (TAAJ_SEGMENT_SPACING: user.ld),
# which costs no padding, and a kernel with 16 or 64 KiB pages can load
# them (K205).
TAAJ_A64_SEGMENTS = --defsym=TAAJ_SEGMENT_SPACING=0x10000
TAAJ_A64_LDFLAGS = $(TAAJ_LDFLAGS) -z max-page-size=4096 $(TAAJ_A64_SEGMENTS)
cprogs-aarch64: $(CRYPTO_C_DIR)/aarch64/libtaaj_audited.a
ifeq ($(HAVE_CC),yes)
	cd $(LIBC_DIR) && $(USER_CARGO) build --release --target $(USER_A64_TARGET)
	@if $(call libc-stale,$(C_A64_BIN)/libc.a,$(LIBC_A64_RUST)); then \
	    mkdir -p $(C_A64_BIN)/lib/libm/ld128 $(C_A64_BIN)/lib/musl && \
	    for part in $(LIBC_C_A64); do \
	        clang $(TAAJ_A64_CFLAGS) $(LIBC_PART_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; libm/ld128/*) echo $(LIBC_LD128_FLAGS);; esac) -c $(LIBC_DIR)/c/$$part.c -o $(C_A64_BIN)/lib/$$part.o || exit 1; \
	    done && \
	    cp $(LIBC_A64_RUST) $(C_A64_BIN)/libc.a.new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE) $(C_A64_BIN)/libc.a.new && \
	    ar rs $(C_A64_BIN)/libc.a.new $(addprefix $(C_A64_BIN)/lib/,$(addsuffix .o,$(LIBC_C_A64))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(C_A64_BIN)/libc.a.new && \
	    { $(call replace-if-changed,$(C_A64_BIN)/libc.a); }; \
	else echo "  libc.a (AArch64) is up to date"; fi
	@for program in $(C_A64_PROGRAMS); do \
	    echo "  CC      $$program.c (AArch64)"; \
	    clang $(TAAJ_A64_CFLAGS) -c $(LIBC_DIR)/programs/$$program.c -o $(C_A64_BIN)/$$program.o || exit 1; \
	    ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/$$program.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/$$program || exit 1; \
	done
else
	@echo "Clang or lld not found: no C programs for AArch64 (sudo apt install clang lld)"
endif

# libtaajui for AArch64 (k275-capi-1): as taajui64, and notes with it.
TAAJUI_A64_A = $(C_A64_BIN)/libtaajui.a
taajui-aarch64: cprogs-aarch64
ifeq ($(HAVE_CC),yes)
	@echo "Building libtaajui (AArch64)..."
	cd $(TAAJUI_DIR) && $(USER_CARGO) build --release --target $(USER_A64_TARGET)
	$(call taajui-archive,$(TAAJUI_DIR)/target/$(USER_A64_TARGET)/release/libtaajui.a,$(C_A64_BIN))
	@echo "  CC      $(NOTES_C) (AArch64)"
	@clang $(TAAJ_A64_CFLAGS) -c $(NOTES_C) -o $(C_A64_BIN)/notes.o
	@ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/notes.o $(TAAJUI_A64_A) $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/notes
	@for app in $(C_APP_PROGRAMS); do \
	    echo "  CC      $(TAAJUI_DIR)/c/$$app.c (AArch64)"; \
	    clang $(TAAJ_A64_CFLAGS) -c $(TAAJUI_DIR)/c/$$app.c -o $(C_A64_BIN)/$$app.o \
	        && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/$$app.o $(TAAJUI_A64_A) $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/$$app || exit 1; \
	done
else
	@echo "Clang or lld not found: no libtaajui for AArch64 (sudo apt install clang lld)"
endif

pdpmake-aarch64: cprogs-aarch64
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(C_A64_BIN)/pdpmake
	@for part in $(PDPMAKE_PARTS); do \
	    echo "  CC      ports/pdpmake/$$part.c (AArch64)"; \
	    clang $(TAAJ_A64_CFLAGS) -Wno-sign-compare -c ports/pdpmake/$$part.c -o $(C_A64_BIN)/pdpmake/$$part.o || exit 1; \
	done
	@ld.lld $(TAAJ_A64_LDFLAGS) $(addprefix $(C_A64_BIN)/pdpmake/,$(addsuffix .o,$(PDPMAKE_PARTS))) $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/make
endif

kernel-aarch64: user-aarch64 cprogs-aarch64
	cd $(KERNEL64_DIR) && cargo build --release --target $(KERNEL_A64_TARGET) $(KERNEL_A64_FEATURES) $(if $(KERNEL64_FEATURES),--features $(KERNEL64_FEATURES))
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL_A64_ELF)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(LLVM_OBJCOPY) $(KERNEL_A64_IMAGE_FLAGS) $(KERNEL_A64_ELF) $(KERNEL_A64_IMAGE).new && mv -f $(KERNEL_A64_IMAGE).new $(KERNEL_A64_IMAGE)

# The disk the AArch64 boot test attaches: as the PC's, with the
# programs compiled for the other CPU.
A64_USER_BIN  = user/target/$(USER_A64_TARGET)/release
A64_TEST_DISK = $(BUILD_DIR)/aarch64/keys.disk
aarch64-test-disk: user-aarch64 cprogs-aarch64 tfstool-rs
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(A64_TEST_DISK),$(A64_USER_BIN),$(C_A64_BIN),$(BOOT_TEST_DISK_BLOCKS))

# The disk `make run-aarch64` attaches: as the PC's run-disk - a 16 MiB
# TaajFS volume kept from one run to the next, its programs replaced
# with the ones just built.
RUN_A64_DISK = $(BUILD_DIR)/aarch64/taaj-disk.img
run-aarch64-disk: user-aarch64 cprogs-aarch64 taajui-aarch64 pdpmake-aarch64 tcc-aarch64 cxx-aarch64 zlib-aarch64 nasm-aarch64 git-aarch64 $(if $(filter 1 yes,$(VPLAY)),vplay-aarch64-for-disk) tfstool-rs roots terminfo-package-aarch64 locale-package-aarch64 $(IPADIC_WORDS) $(if $(filter yes,$(RUN_LIBC_PACKAGE)),libc-package-aarch64 libc-dev-package-aarch64 cxx-package-aarch64)
	@mkdir -p $(BUILD_DIR)/aarch64
	@[ -f $(RUN_A64_DISK) ] || { $(TFSTOOL_RS) mkfs $(RUN_A64_DISK) $(RUN_DISK_BLOCKS) > /dev/null && truncate -s $$(($(RUN_DISK_BLOCKS) * 4096)) $(RUN_A64_DISK) \
	    && printf 'Hello from the host\n' > $(RUN_A64_DISK).welcome && $(TFSTOOL_RS) put $(RUN_A64_DISK) welcome $(RUN_A64_DISK).welcome > /dev/null \
	    && echo "Made a new disk: $(RUN_A64_DISK)"; }
	@rm -f $(RUN_A64_DISK).tosign $(RUN_A64_DISK).topack
	@for program in $(DISK_PROGRAMS) $(APP_PROGRAMS) $(PAGED_DISK_PROGRAMS); do \
	    $(call put-signed-program,$(RUN_A64_DISK),$$program,$(A64_USER_BIN)/$$program) || exit 1; \
	done
	@for program in $(C_PROGRAMS) $(if $(filter yes,$(HAVE_CC)),$(C_APP_PROGRAMS)); do \
	    $(call put-signed-program,$(RUN_A64_DISK),$$program,$(C_A64_BIN)/$$program) || exit 1; \
	done
	@TFSTOOL=$(TFSTOOL_RS) tools/put-zoneinfo.sh $(RUN_A64_DISK) $(TZ_RUN_ZONES)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-roots.sh $(RUN_A64_DISK) $(ROOTS_DIR)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-hosts.sh $(RUN_A64_DISK)
	@# The machine's sshd on at boot, as on the PC's run disk (sshd-boot-1).
	@TFSTOOL=$(TFSTOOL_RS) tools/put-enabled.sh $(RUN_A64_DISK) sshd
	@TFSTOOL=$(TFSTOOL_RS) tools/put-fonts.sh $(RUN_A64_DISK)
	$(call put-terminfo-package,$(RUN_A64_DISK))
	$(call put-locale-package,$(RUN_A64_DISK))
	$(call put-site,$(RUN_A64_DISK))
	$(call put-complete,$(RUN_A64_DISK))
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-tcc.sh $(RUN_A64_DISK) $(TCC_A64_DIR) $(C_A64_BIN)/libc.a
	@echo "$(TCC_A64_DIR)/tcc" >> $(RUN_A64_DISK).tosign
	@TFSTOOL=$(TFSTOOL_RS) tools/put-zlib.sh $(RUN_A64_DISK) $(C_A64_BIN)/libz.a
	@TFSTOOL=$(TFSTOOL_RS) tools/put-sources.sh $(RUN_A64_DISK) aarch64 $(TCC_A64_DIR)
	@for program in $(CXX_PROGRAMS); do \
	    $(call put-signed-program,$(RUN_A64_DISK),$$program,$(CXX_A64_DIR)/bin/$$program) || exit 1; \
	done
	@$(call put-signed-program,$(RUN_A64_DISK),make,$(C_A64_BIN)/make)
	@$(call put-signed-program,$(RUN_A64_DISK),nasm,$(NASM_A64_DIR)/nasm)
	@$(call put-signed-program,$(RUN_A64_DISK),ndisasm,$(NASM_A64_DIR)/ndisasm)
	@$(call put-signed-program,$(RUN_A64_DISK),git,$(GIT_A64_DIR)/git)
	@$(call put-signed-program,$(RUN_A64_DISK),git-remote-http,$(A64_USER_BIN)/git-remote-http)
	@$(call put-signed-program,$(RUN_A64_DISK),git-remote-https,$(A64_USER_BIN)/git-remote-https)
	@$(call put-signed-program,$(RUN_A64_DISK),ssh,$(A64_USER_BIN)/ssh)
	@$(call put-signed-program,$(RUN_A64_DISK),sshd,$(A64_USER_BIN)/sshd)
	$(call put-vplay,$(RUN_A64_DISK),$(VPLAY_A64_DIR)/vplay)
	@clang $(TAAJ_A64_CFLAGS) -c $(THREADS_C) -o $(C_A64_BIN)/threads.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/threads.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/threads
	@$(call put-signed-program,$(RUN_A64_DISK),threads,$(C_A64_BIN)/threads)
	@clang $(TAAJ_A64_CFLAGS) -c $(BIGMEM_C) -o $(C_A64_BIN)/bigmem.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/bigmem.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/bigmem
	@$(call put-signed-program,$(RUN_A64_DISK),bigmem,$(C_A64_BIN)/bigmem)
	@clang $(TAAJ_A64_CFLAGS) -c $(BASICS_C) -o $(C_A64_BIN)/basics.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/basics.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/basics
	@$(call put-signed-program,$(RUN_A64_DISK),basics,$(C_A64_BIN)/basics)
	@clang $(TAAJ_A64_CFLAGS) -c $(GROUND_C) -o $(C_A64_BIN)/ground.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/ground.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/ground
	@$(call put-signed-program,$(RUN_A64_DISK),ground,$(C_A64_BIN)/ground)
	@clang $(TAAJ_A64_CFLAGS) $(ZLIB_CFLAGS) -c $(GROUND2_C) -o $(C_A64_BIN)/ground2.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/ground2.o $(C_A64_BIN)/libz.a $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/ground2
	@$(call put-signed-program,$(RUN_A64_DISK),ground2,$(C_A64_BIN)/ground2)
	@clang $(TAAJ_A64_CFLAGS) -c $(HANDLES_C) -o $(C_A64_BIN)/handles.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/handles.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/handles
	@$(call put-signed-program,$(RUN_A64_DISK),handles,$(C_A64_BIN)/handles)
	@clang $(TAAJ_A64_CFLAGS) -c $(NAMESPACE_C) -o $(C_A64_BIN)/namespace.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/namespace.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/namespace
	@$(call put-signed-program,$(RUN_A64_DISK),namespace,$(C_A64_BIN)/namespace)
	@clang $(TAAJ_A64_CFLAGS) -c $(AT_C) -o $(C_A64_BIN)/at.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/at.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/at
	@$(call put-signed-program,$(RUN_A64_DISK),at,$(C_A64_BIN)/at)
	@clang $(TAAJ_A64_CFLAGS) -c $(TMP_C) -o $(C_A64_BIN)/tmptest.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/tmptest.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/tmptest
	@clang $(TAAJ_A64_CFLAGS) -c $(DEV_C) -o $(C_A64_BIN)/devtest.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/devtest.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/devtest
	@clang $(TAAJ_A64_CFLAGS) -c $(PROC_C) -o $(C_A64_BIN)/proctest.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/proctest.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/proctest
	@$(call put-signed-program,$(RUN_A64_DISK),tmptest,$(C_A64_BIN)/tmptest)
	@$(call put-signed-program,$(RUN_A64_DISK),devtest,$(C_A64_BIN)/devtest)
	@$(call put-signed-program,$(RUN_A64_DISK),proctest,$(C_A64_BIN)/proctest)
	@clang $(TAAJ_A64_CFLAGS) -c $(PAGES_C) -o $(C_A64_BIN)/pages.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/pages.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/pages
	@$(call put-signed-program,$(RUN_A64_DISK),pages,$(C_A64_BIN)/pages)
ifeq ($(RUN_LIBC_PACKAGE),yes)
	@# The shared libraries' packages, as on the PC's run disk
	@# (small-tools-1): libc, libc-dev, libunwind, libc++.
	$(call put-libc-package,$(RUN_A64_DISK),$(LIBC_PKG_A64))
	$(call put-libc-dev-package,$(RUN_A64_DISK),$(LIBC_DEV_PKG_A64))
	$(call put-store-package,$(RUN_A64_DISK),$(LIBUNWIND_PKG_A64),libunwind)
	$(call put-store-package,$(RUN_A64_DISK),$(LIBCXX_PKG_A64),libc++)
endif
endif
	@$(call put-signed-program,$(RUN_A64_DISK),threadcheck,$(A64_USER_BIN)/threadcheck)
	$(call install-run-packages,$(RUN_A64_DISK))
ifeq ($(HAVE_CC),yes)
	@# notes and its menu entry's package (k275-capi-1), as on the PC's
	@# (put as put-notes does, not as a J100 package: see run-disk).
	@$(TFSTOOL_RS) rm $(RUN_A64_DISK) bin/notes > /dev/null 2>&1; $(TFSTOOL_RS) put $(RUN_A64_DISK) bin/notes $(C_A64_BIN)/notes > /dev/null && echo "$(C_A64_BIN)/notes" >> $(RUN_A64_DISK).tosign
	$(call notes-package,$(C_A64_BIN))
	$(call put-store-package,$(RUN_A64_DISK),$(C_A64_BIN)/notes-$(PACKAGE_VERSION).pkg,notes)
endif
	$(call sign-run-disk,$(RUN_A64_DISK))

# The serial port is this terminal: what you type goes to the shell.
# Ctrl+A, then X, leaves QEMU. RUN_A64 adds QEMU options:
#   make run-aarch64 RUN_A64="-M virt,gic-version=3"
# RUN_A64_DEVICES is the disk and the network card (on QEMU's own
# little network); give it empty for a machine without them, or
# devices of your own:
#   make run-aarch64 RUN_A64_DEVICES=
RUN_A64_DEVICES = -drive file=$(RUN_A64_DISK),if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 \
                  -netdev user,id=n0 -device virtio-net-device,netdev=n0
run-aarch64: kernel-aarch64 run-aarch64-disk
	@echo "(to leave QEMU: Ctrl+A, then X)"
	qemu-system-aarch64 -M virt -cpu cortex-a72 -smp 4 -m $(RUN_MEMORY) -nographic -kernel $(KERNEL_A64_IMAGE) $(RUN_A64_DEVICES) $(RUN_A64)

# The same machine with a screen: QEMU's window shows the ramfb screen,
# and takes the keys (a virtio keyboard) and the pointer (a virtio
# tablet - the arrow follows QEMU's own pointer, with nothing to grab).
# The serial port is the kernel's log, in this terminal. Close the
# window to leave. RUN_A64_DISPLAY picks QEMU's window kind:
#   make run-aarch64-screen RUN_A64_DISPLAY="-display sdl"
RUN_A64_DISPLAY =
run-aarch64-screen: kernel-aarch64 run-aarch64-disk
	qemu-system-aarch64 -M virt -cpu cortex-a72 -smp 4 -m $(RUN_MEMORY) -serial stdio $(RUN_A64_DISPLAY) -kernel $(KERNEL_A64_IMAGE) \
	    -device ramfb -device virtio-keyboard-device -device virtio-tablet-device $(RUN_A64_DEVICES) $(RUN_A64)

# Boots on several machines, and one deliberate fault.
aarch64-test: user-aarch64
ifeq ($(HAVE_A64),yes)
	$(KERNEL64_DIR)/scripts/aarch64-test.sh $(BUILD_DIR) $(LLVM_OBJCOPY)
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run (sudo apt install qemu-system-arm llvm)"
endif

# The watchdog on AArch64 (K223, k223-arm-1): with a GICv3 the kernel
# masks interrupts by priority, so pseudo-NMIs still reach a CPU stuck
# with its interrupts off. Three boots (scripts/aarch64-hang-test.sh): a
# CPU hung, found by a beat and told where it was by the dump's
# pseudo-NMI; every CPU hung, found by the timer's pseudo-NMI;
# `pseudo_nmi=0`, PSTATE.I again. About 2 minutes. After HAVE_A64 is
# set (above): a recipe's `ifeq` is read where the target is.
.PHONY: aarch64-hang-test
aarch64-hang-test: user-aarch64
ifeq ($(HAVE_A64),yes)
	@$(KERNEL64_DIR)/scripts/aarch64-hang-test.sh $(BUILD_DIR) $(LLVM_OBJCOPY)
	@echo "aarch64-hang-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 hang boots are not run"
endif

# The AArch64 half of numa64-test (K256): the same four nodes, from the
# device tree's numa-node-id and distance map.
aarch64-numa-test: kernel-aarch64
ifeq ($(HAVE_A64),yes)
	@echo "Booting the AArch64 kernel on four NUMA nodes (serial log: $(BUILD_DIR)/aarch64/numa.log)..."
	@$(KERNEL64_DIR)/scripts/numa-test.sh aarch64 $(KERNEL_A64_IMAGE) $(BUILD_DIR)/aarch64/numa.log
	@echo "aarch64-numa-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 NUMA boot is not run"
endif

# RISC-V 64 (K169, Era 28): the kernel as far as the port has come -
# traps, memory, the PLIC and the timer, threads, on one hart; no
# programs yet. Built on every machine (so a change that breaks the
# RISC-V build shows at once), booted where QEMU for RISC-V is installed
# (qemu-system-misc's qemu-system-riscv64, with OpenSBI as its firmware).
KERNEL_RV64_TARGET = riscv64imac-unknown-none-elf
KERNEL_RV64_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_RV64_TARGET)/release/kernel64
KERNEL_RV64_IMAGE  = $(BUILD_DIR)/riscv64/Image
HAVE_RV64          := $(shell command -v qemu-system-riscv64 >/dev/null && [ -n "$(LLVM_OBJCOPY)" ] && echo yes)

# The programs first: the kernel embeds them (programs.rs), as
# AArch64's does - every one built for RISC-V, and ctls for the boot's
# check of the C library's thread-locals.
# RISC-V and LoongArch C is compiled by the system's clang (LLVM 18 here),
# not host-tools' LLVM 23: tools/build-host-llvm.sh builds 23 for X86 and
# AArch64 only, and with it first on PATH crypto's C (then its build script, now tools/crypto-c.sh) stopped:
# 'No available targets are compatible with triple "riscv64-unknown-unknown-elf"'
# (night-b2's night test, 2026-12-12 - a tree without host-tools built them
# with the system's clang, so the branches' own runs passed).
user-riscv64 cprogs-riscv64 cprogs-riscv64-locked kernel-riscv64 riscv64-disk kernel-loongarch64: PATH := $(SYSTEM_PATH)
kernel-riscv64: user-riscv64
	$(MAKE) --no-print-directory cprogs-riscv64 C_RV64_PROGRAMS=ctls
	cd $(KERNEL64_DIR) && cargo build --release --target $(KERNEL_RV64_TARGET)
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL_RV64_ELF)
	@mkdir -p $(BUILD_DIR)/riscv64
	$(LLVM_OBJCOPY) -O binary $(KERNEL_RV64_ELF) $(KERNEL_RV64_IMAGE).new && mv -f $(KERNEL_RV64_IMAGE).new $(KERNEL_RV64_IMAGE)

riscv64-test: kernel-riscv64
ifeq ($(HAVE_RV64),yes)
	$(KERNEL64_DIR)/scripts/riscv64-test.sh $(KERNEL_RV64_IMAGE) $(LLVM_OBJCOPY)
else
	@echo "qemu-system-riscv64 not found: the RISC-V kernel was built, its boots are not run (sudo apt install qemu-system-misc)"
endif

# LoongArch64 (K170): the fourth CPU's first step - exceptions, its own
# page tables and TLB refill, the constant timer, threads, on one CPU;
# since k170-loong-1 the programs' checks (user mode, IPC, files, kill,
# ctls), its programs embedded as RISC-V's (user-loongarch64, below).
# Asked for by name only (kernel-loongarch64,
# loongarch64-test): not on `make`'s default path nor test64's until the
# port has come further. The target is added to the pinned toolchain
# here, not in rust-toolchain.toml, so that no other build fetches it.
# QEMU's `-kernel` takes the ELF file itself (hw/loongarch/boot.c), so
# there is no flat image.
KERNEL_LA64_TARGET = loongarch64-unknown-none-softfloat
KERNEL_LA64_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_LA64_TARGET)/release/kernel64
HAVE_LA64          := $(shell command -v qemu-system-loongarch64 >/dev/null && echo yes)

kernel-loongarch64: user-loongarch64
	$(MAKE) --no-print-directory cprogs-loongarch64 C_LA64_PROGRAMS=ctls
	@cd $(KERNEL64_DIR) && rustup target list --installed | grep -qx $(KERNEL_LA64_TARGET) \
	    || rustup target add $(KERNEL_LA64_TARGET)
	cd $(KERNEL64_DIR) && cargo build --release --target $(KERNEL_LA64_TARGET)
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL_LA64_ELF)

loongarch64-test: kernel-loongarch64
ifeq ($(HAVE_LA64),yes)
	$(KERNEL64_DIR)/scripts/loongarch64-test.sh $(KERNEL_LA64_ELF) $(BUILD_DIR)/loongarch64
else
	@echo "qemu-system-loongarch64 not found: the LoongArch kernel was built, its boots are not run (sudo apt install qemu-system-misc)"
endif

# MIPS64 little-endian (K173, k173-3): the seventh CPU's kernel -
# exceptions, the XTLB refill over its own page tables, CP0's timer,
# threads, on QEMU's Malta with a 48-bit core (Loongson-3A1000); since
# k173-4 the i8259 pair, and init, the services and the shell on the
# serial line (mips64el-test's init boot types a command at it).
# Asked for by name only (kernel-mips64el, mips64el-test), as LoongArch's.
# Rust has no bare-metal MIPS target ready-built, so the kernel's target
# is its own JSON (kernel/kernel64/mips64el-unknown-none-softfloat.json),
# with core, alloc and compiler_builtins from the pinned toolchain's
# rust-src (build-std, RUSTC_BOOTSTRAP=1 as for user/). QEMU's `-kernel`
# takes the ELF file itself. qemu-system-mips64el is Debian's
# qemu-system-mips: on PATH, or unpacked in ~/opt/qemu-misc.
KERNEL_MIPS64EL_TARGET = mips64el-unknown-none-softfloat
KERNEL_MIPS64EL_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_MIPS64EL_TARGET)/release/kernel64
QEMU_MIPS64EL         ?= $(shell command -v qemu-system-mips64el || ls $(HOME)/opt/qemu-misc/usr/bin/qemu-system-mips64el 2>/dev/null)

# The kernel embeds every program (programs.rs: init, the services and
# the shell since k173-4), from user-mips64el's target directory: built
# first, the same list as user-mips64el's.
KERNEL_MIPS64EL_BINS = $(USER_MIPS64EL_BINS)
kernel-mips64el: PATH := $(SYSTEM_PATH)
kernel-mips64el: $(CRYPTO_C_DIR)/mips64el/libtaaj_audited.a user-files-check
	cd user && $(MIPS64EL_CARGO) build --release --target ../targets/$(USER_MIPS64EL_TARGET).json $(addprefix --bin ,$(KERNEL_MIPS64EL_BINS))
	cd $(KERNEL64_DIR) && RUSTC_BOOTSTRAP=1 cargo build --release --target $(KERNEL_MIPS64EL_TARGET).json -Zjson-target-spec \
	    -Zbuild-std=core,alloc,compiler_builtins -Zbuild-std-features=compiler-builtins-mem
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL_MIPS64EL_ELF)

# The init boot's disk (k173-5): on Malta's PCI bus, behind the
# GT-64120, a virtio-blk-pci disk - since k173-7 the test disk,
# mips64el-disk (below): the shell runs C programs from it.
mips64el-test: kernel-mips64el mips64el-disk
ifneq ($(QEMU_MIPS64EL),)
	QEMU=$(QEMU_MIPS64EL) $(KERNEL64_DIR)/scripts/mips64el-test.sh $(KERNEL_MIPS64EL_ELF) $(BUILD_DIR)/mips64el $(MIPS64EL_DISK)
else
	@echo "qemu-system-mips64el not found: the MIPS64 kernel was built, its boots are not run (sudo apt install qemu-system-mips)"
endif

# SPARC64 (K173, k173-4): the eighth CPU's kernel, first step - the trap
# table and the register windows' spill and fill, the TLB miss handler
# over its own page tables (8 KiB pages), %tick as the timer, threads, on
# QEMU's sun4u under OpenBIOS; since k173-5 programs (the user checks,
# IPC, files, kill); then off.
# Asked for by name only (kernel-sparc64, sparc64-test), as MIPS's: its
# own target JSON (kernel/kernel64/sparc64-unknown-none.json), build-std.
# QEMU's sun4u `-kernel` takes a raw image, loaded at 0x404000: the ELF
# file made flat (llvm-objcopy). qemu-system-sparc64 is Debian's
# qemu-system-sparc: on PATH, or unpacked in ~/opt/qemu-misc.
KERNEL_SPARC64_TARGET = sparc64-unknown-none
KERNEL_SPARC64_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_SPARC64_TARGET)/release/kernel64
KERNEL_SPARC64_IMAGE  = $(BUILD_DIR)/sparc64/kernel.bin
QEMU_SPARC64         ?= $(shell command -v qemu-system-sparc64 || ls $(HOME)/opt/qemu-misc/usr/bin/qemu-system-sparc64 2>/dev/null)

# k173-5: programs - the kernel embeds every one user-sparc64 builds
# (programs.rs), so they are built first, the same list.
kernel-sparc64: PATH := $(SYSTEM_PATH)
kernel-sparc64: $(CRYPTO_C_DIR)/sparc64/libtaaj_audited.a user-files-check
	cd user && $(SPARC64_CARGO) build --release --target ../targets/$(USER_SPARC64_TARGET).json $(addprefix --bin ,$(USER_SPARC64_BINS))
	cd $(KERNEL64_DIR) && RUSTC_BOOTSTRAP=1 cargo build --release --target $(KERNEL_SPARC64_TARGET).json -Zjson-target-spec \
	    -Zbuild-std=core,alloc,compiler_builtins -Zbuild-std-features=compiler-builtins-mem
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL_SPARC64_ELF)
	@mkdir -p $(dir $(KERNEL_SPARC64_IMAGE))
	$(LLVM_OBJCOPY) -O binary $(KERNEL_SPARC64_ELF) $(KERNEL_SPARC64_IMAGE)

# The init boot's disk (k173-6): a virtio-blk-pci disk in the Sabre
# bridge's bus B - since k173-7 the test disk, sparc64-disk (below), as
# MIPS64's.
sparc64-test: kernel-sparc64 sparc64-disk
ifneq ($(QEMU_SPARC64),)
	QEMU=$(QEMU_SPARC64) $(KERNEL64_DIR)/scripts/sparc64-test.sh $(KERNEL_SPARC64_IMAGE) $(BUILD_DIR)/sparc64 $(SPARC64_DISK)
else
	@echo "qemu-system-sparc64 not found: the SPARC64 kernel was built, its boots are not run (sudo apt install qemu-system-sparc)"
endif

# K175 (k175-1): the 32-bit build's first step - what can be checked
# without a 32-bit kernel, by building. abi for i686 (its layouts'
# assertions run in that build: every repr(C) field at its 64-bit place,
# though i686 aligns a u64 to 4) and for ARMv7-A; user's library checked
# for i686. The targets are TheTaaJ's own (targets/): Rust has no
# bare-metal i686 target ready-built. By name only, as
# kernel-loongarch64; the 32-bit kernel itself is kernel-i686, below.
# k175-6a: every program of user's checked for i686 (debug, gs and peek
# have i686 cases now); the C half of libc (every file of LIBC_C_X86:
# i686's long double is the x87's too) and the C programs compiled for
# i686 against libc's ILP32 headers. The C flags are the x86_64 ones'
# for i686: SSE2 as the Rust programs' target (pentium4),
# position-independent, no red zone to switch off (i386's convention has
# none). k175-6b: libc's Rust half built for i686 too (release, as
# libc64's), with crypto's audited C for i686 (tools/crypto-c.sh i686),
# and put together with the C half as libc64 does: build/i686-check/
# c/libc.a, the i686 C library - built, not linked into anything yet
# (the C programs are compiled only: linking needs i686's user.ld).
I686_CHECK_DIR = $(BUILD_DIR)/i686-check
LIBC_I686_RUST_A = $(I686_CHECK_DIR)/i686-unknown-none-hardfloat/release/libc.a
TAAJ_I686_CFLAGS = --target=i686-unknown-none-elf -march=pentium4 -mfpmath=sse \
                   -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding -fno-ident \
                   $(TAAJ_STACK_FLAGS) -fPIE \
                   -nostdlibinc -isystem $(LIBC_DIR)/include

check-i686: $(CRYPTO_C_DIR)/i686/libtaaj_audited.a
	cd kernel/abi && RUSTC_BOOTSTRAP=1 cargo build --offline -q --lib -Zbuild-std=core -Zjson-target-spec \
	    --target $(abspath targets/i686-unknown-none.json) --target-dir $(abspath $(I686_CHECK_DIR))
	cd kernel/abi && RUSTC_BOOTSTRAP=1 cargo build --offline -q --lib -Zbuild-std=core \
	    --target armv7a-none-eabi --target-dir $(abspath $(I686_CHECK_DIR))
	cd user && $(USER_CARGO) check --offline -q --lib --bins -Zjson-target-spec \
	    --target ../targets/i686-unknown-none-hardfloat.json --target-dir $(abspath $(I686_CHECK_DIR))
	cd $(LIBC_DIR) && $(USER_CARGO) build --release --offline -q -Zjson-target-spec \
	    --target ../targets/i686-unknown-none-hardfloat.json --target-dir $(abspath $(I686_CHECK_DIR))
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(I686_CHECK_DIR)/c/libm $(I686_CHECK_DIR)/c/musl $(I686_CHECK_DIR)/c/programs
	@for part in $(LIBC_C_X86); do \
	    clang $(TAAJ_I686_CFLAGS) $(LIBC_PART_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; esac) -c $(LIBC_DIR)/c/$$part.c -o $(I686_CHECK_DIR)/c/$$part.o || exit 1; \
	done
	@for program in $(C_PROGRAMS); do \
	    clang $(TAAJ_I686_CFLAGS) -c $(LIBC_DIR)/programs/$$program.c -o $(I686_CHECK_DIR)/c/programs/$$program.o || exit 1; \
	done
	@cp $(LIBC_I686_RUST_A) $(I686_CHECK_DIR)/c/libc.a.new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE) $(I686_CHECK_DIR)/c/libc.a.new && \
	    ar rs $(I686_CHECK_DIR)/c/libc.a.new $(addprefix $(I686_CHECK_DIR)/c/,$(addsuffix .o,$(LIBC_C_X86))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(I686_CHECK_DIR)/c/libc.a.new && \
	    mv $(I686_CHECK_DIR)/c/libc.a.new $(I686_CHECK_DIR)/c/libc.a
	@echo "check-i686: libc's C half ($(words $(LIBC_C_X86)) files) and $(words $(C_PROGRAMS)) C programs compiled for i686; libc.a for i686 in $(I686_CHECK_DIR)/c"
else
	@echo "Clang or lld not found: libc's C half not compiled for i686 (sudo apt install clang lld)"
endif

# The i686 kernel (K175, k175-5a): kernel64 built for the 32-bit PC, its
# first slice - the multiboot-1 entry with PAE boot tables, the GDT, TSS
# and IDT, COM1, the panic path; the rest panics naming k175-5b. Linked
# at 0x80100000, loaded at 1 MiB (linker-i686.ld). TheTaaJ's own target
# (targets/i686-unknown-none.json, soft float), so core and alloc are
# built from rust-src, the memory functions with them. The file is
# checked as a multiboot loader will read it (scripts/i686-elf-check.py),
# no boot needed. By name only, as kernel-loongarch64. A multiboot-1
# ELF is what QEMU's `-kernel` boots on a PC: run-i686.
# k175-5b-2: the kernel runs programs - user-i686 builds them first
# (every program of user's but kbd and port, the PC's PS/2 and port
# checks, as AArch64's list), and the kernel embeds them (programs.rs),
# as RISC-V's does. The link is user.ld's, as every CPU's: a static PIE
# whose R_386_RELATIVE entries (.rel.dyn) go with the constants.
KERNEL_I686_TARGET = i686-unknown-none
KERNEL_I686_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_I686_TARGET)/release/kernel64
USER_I686_TARGET   = i686-unknown-none-hardfloat
USER_I686_BINS    := $(filter-out kbd port,$(patsubst user/src/bin/%.rs,%,$(wildcard user/src/bin/*.rs)))

user-i686: $(CRYPTO_C_DIR)/i686/libtaaj_audited.a user-files-check
	cd user && $(USER_CARGO) build --release -Zjson-target-spec --target ../targets/$(USER_I686_TARGET).json $(addprefix --bin ,$(USER_I686_BINS))

# The first C program on i686 (k175-5b-2), as RISC-V's first: ctls, the
# C library's thread-locals through GS (k175-6b's contract), checked by
# the boot by its exit code. Linked against check-i686's libc.a with
# user.ld, its thread-local template 32 bytes past a multiple of 64 as
# RISC-V's ctls is (libc/programs/ctls.c says why; lld's warning about
# it is the point). In build/c-i686, which the kernel embeds.
C_I686_BIN       = $(BUILD_DIR)/c-i686
TAAJ_I686_LDFLAGS = $(TAAJ_LDFLAGS)
ctls-i686: check-i686
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(C_I686_BIN)
	sed 's/^    \.tdata :/    .tdata ALIGN(64) + 32 :/' user/user.ld > $(C_I686_BIN)/ctls.ld
	@grep -q 'ALIGN(64) + 32' $(C_I686_BIN)/ctls.ld
	clang $(TAAJ_I686_CFLAGS) -DCTLS_OFFSET=32 -c $(LIBC_DIR)/programs/ctls.c -o $(C_I686_BIN)/ctls.o
	@ld.lld $(filter-out -T user/user.ld,$(TAAJ_I686_LDFLAGS)) -T $(C_I686_BIN)/ctls.ld $(C_I686_BIN)/ctls.o $(I686_CHECK_DIR)/c/libc.a -o $(C_I686_BIN)/ctls 2>&1 \
	    | grep -v "is not a multiple of alignment" || true
	@test $(C_I686_BIN)/ctls -nt $(C_I686_BIN)/ctls.o || { echo "ctls: the link with its offset template failed"; exit 1; }
else
	@echo "Clang or lld not found: ctls cannot be built for i686 (sudo apt install clang lld)"; exit 1
endif

# The C programs for i686 (k175-7), for the i686 disk: every one of
# C_PROGRAMS, compiled by check-i686 already (build/i686-check/c/
# programs), linked here against its libc.a with user.ld, as ctls is.
# Into build/c-i686, beside ctls.
cprogs-i686: check-i686
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(C_I686_BIN)
	@for program in $(C_PROGRAMS); do \
	    ld.lld $(TAAJ_I686_LDFLAGS) $(I686_CHECK_DIR)/c/programs/$$program.o $(I686_CHECK_DIR)/c/libc.a -o $(C_I686_BIN)/$$program || exit 1; \
	done
	@echo "cprogs-i686: $(words $(C_PROGRAMS)) C programs linked for i686 in $(C_I686_BIN)"
else
	@echo "Clang or lld not found: the C programs cannot be built for i686 (sudo apt install clang lld)"; exit 1
endif

# The i686 disk (k175-7): the test disk made for the 32-bit PC, as
# RISC-V's (make-test-disk-from) - every program a signed package,
# built for i686, the host's files (welcome, long, docs) - without the
# apps (no screen driver on i686 yet). Made afresh each time; booted by
# i686-test's disk boot on a virtio disk (PCI, k175-7). ipcbench is
# signed into its list too, for i686-test's jit boot to put in /bin
# (ports-32-jit-1), as ipcbench-test puts it on its own disks.
I686_USER_BIN = user/target/$(USER_I686_TARGET)/release
I686_DISK     = $(BUILD_DIR)/i686/taaj-disk.img
i686-disk: user-i686 cprogs-i686 tfstool-rs
	@mkdir -p $(BUILD_DIR)/i686
	$(call make-test-disk-from,$(I686_DISK),$(I686_USER_BIN),$(C_I686_BIN),$(RUN_DISK_BLOCKS))
	$(call sign-disk-for,$(I686_DISK),ipcbench=$(I686_USER_BIN)/ipcbench)
	@echo "i686-disk: $(I686_DISK)"

kernel-i686: user-i686 ctls-i686
	cd $(KERNEL64_DIR) && RUSTC_BOOTSTRAP=1 cargo build --release -Zbuild-std=core,alloc \
	    -Zbuild-std-features=compiler-builtins-mem -Zjson-target-spec --target $(abspath targets/$(KERNEL_I686_TARGET).json)
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL_I686_ELF)
	python3 $(KERNEL64_DIR)/scripts/i686-elf-check.py $(KERNEL_I686_ELF)

# k175-7: with the i686 disk (on a virtio disk) and a network card.
run-i686: kernel-i686 i686-disk
	qemu-system-i386 -m 1G -display none -serial stdio -no-reboot -kernel $(KERNEL_I686_ELF) \
	    -drive file=$(I686_DISK),if=none,format=raw,id=d0 -device virtio-blk-pci,drive=d0 \
	    -netdev user,id=n0 -device virtio-net-pci,netdev=n0

# The i686 kernel's boots (k175-5b-2), as riscv64-test's: one CPU with
# `noinit` - the kernel's checks and the programs' (user mode, ctls,
# IPC, files, kill), then switched off - and one to init and the shell,
# COM1 the terminal, a command typed at the prompt and answered.
# k175-7: a third boot with the i686 disk on a virtio disk and a virtio
# network card (PCI): ls, cat and a program from the disk, an address
# from DHCP, and `poweroff`, through the power service's ACPI.
# k175-8: two memory boots, -m 3G and -m 8G (`noinit hmem`, with KVM
# where /dev/kvm opens): all the RAM counted, high memory reached through
# temporary mappings, hmemcheck programs filling more than the direct map.
# scripts/i686-test.sh says what each must print.
HAVE_I686 := $(shell command -v qemu-system-i386 >/dev/null && echo yes)
i686-test: kernel-i686 i686-disk
ifeq ($(HAVE_I686),yes)
	TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/i686-test.sh $(KERNEL_I686_ELF) $(BUILD_DIR)/i686 $(I686_DISK) $(I686_USER_BIN)/ipcbench
else
	@echo "qemu-system-i386 not found: the i686 kernel was built, its boots are not run (sudo apt install qemu-system-x86)"
endif

# s390x (K172, k172-2): the sixth CPU's kernel, the first big-endian
# one - the SCLP's console, interruptions through the lowcore, its own
# five-level tables, the clock comparator, threads, on one CPU, and the
# first programs (user-s390x's, built in, as RISC-V's). k172-3: the
# channel subsystem's devices (a virtio disk driven by blk over
# virtio-ccw), and init with the shell on the SCLP's console - its
# fourth boot, typed at, with a TaajFS disk holding `welcome` (a line
# for the shell's `source`). k172-4: that disk is s390x-disk, the test
# disk with every program and the C programs built for s390x.
# Asked for by name only (kernel-s390x, s390x-test), as LoongArch's.
# Rust ships no ready-built library for
# s390x-unknown-none-softfloat, so core and alloc are built from the
# pinned toolchain's rust-src (build-std; RUSTC_BOOTSTRAP=1, as user64's
# hard-float target). QEMU's `-kernel` takes the ELF file itself
# (hw/s390x/ipl.c). qemu-system-s390x is Ubuntu's qemu-system-s390x
# package (on PATH, or unpacked in ~/opt/qemu-s390x); QEMU_S390X names
# another binary.
KERNEL_S390X_TARGET = s390x-unknown-none-softfloat
KERNEL_S390X_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_S390X_TARGET)/release/kernel64
QEMU_S390X         ?= $(shell command -v qemu-system-s390x || ls $(HOME)/opt/qemu-s390x/usr/bin/qemu-system-s390x 2>/dev/null || echo qemu-system-s390x)
HAVE_S390X         := $(shell command -v $(QEMU_S390X) >/dev/null && echo yes)

kernel-s390x: PATH := $(SYSTEM_PATH)
kernel-s390x: user-s390x
	cd $(KERNEL64_DIR) && RUSTC_BOOTSTRAP=1 cargo build --release --target $(KERNEL_S390X_TARGET) \
	    -Z build-std=core,alloc -Z build-std-features=compiler-builtins-mem

# s390x's disk (k172-4): the test disk, as RISC-V's (make-test-disk-from)
# - every program a package, built for s390x, the C programs with
# cprogs-s390x's libc - but the debugger (debug), which is not built
# for s390x yet. The init boot of s390x-test runs on it: ls, cat and a
# C program from /bin.
S390X_USER_BIN     = user/target/s390x-cc/$(USER_S390X_TARGET)/release
S390X_INIT_DISK    = $(BUILD_DIR)/s390x/taaj-disk.img
s390x-disk: DISK_PROGRAMS := $(filter-out debug stepee,$(DISK_PROGRAMS))
s390x-disk: user-s390x cprogs-s390x tfstool-rs
	@mkdir -p $(BUILD_DIR)/s390x
	$(call make-test-disk-from,$(S390X_INIT_DISK),$(S390X_USER_BIN),$(C_S390X_BIN))
	@echo "s390x-disk: $(S390X_INIT_DISK)"

s390x-test: kernel-s390x s390x-disk
ifeq ($(HAVE_S390X),yes)
	QEMU_S390X=$(QEMU_S390X) $(KERNEL64_DIR)/scripts/s390x-test.sh $(KERNEL_S390X_ELF) $(BUILD_DIR)/s390x $(S390X_INIT_DISK)
else
	@echo "$(QEMU_S390X) not found: the s390x kernel was built, its boots are not run (sudo apt install qemu-system-s390x)"
endif

# PowerPC64 little-endian (K171, k171-kernel-1): the ninth CPU's
# kernel, first step - QEMU's pseries (POWER9) under SLOF, the radix
# MMU, the console and the power-off through the hypervisor (hcalls,
# RTAS), the decrementer, threads and the user checks' programs, on one
# CPU. Asked for by name only (kernel-ppc64le, ppc64le-test), as MIPS's:
# its own target JSON (kernel/kernel64/powerpc64le-unknown-none-softfloat.json),
# core, alloc and compiler_builtins from rust-src (build-std). QEMU's
# `-kernel` takes the ELF file itself (hw/ppc/spapr.c loads it at 4 MiB
# and SLOF starts it). qemu-system-ppc64 is Debian's qemu-system-ppc: on
# PATH, or unpacked in ~/opt/qemu-ppc; QEMU_PPC64 names another binary.
KERNEL_PPC64LE_TARGET = powerpc64le-unknown-none-softfloat
KERNEL_PPC64LE_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_PPC64LE_TARGET)/release/kernel64
QEMU_PPC64           ?= $(shell command -v qemu-system-ppc64 || ls $(HOME)/opt/qemu-ppc/usr/bin/qemu-system-ppc64 2>/dev/null)

# The kernel embeds every program user-ppc64le builds (programs.rs),
# as s390x's: built first.
kernel-ppc64le: PATH := $(SYSTEM_PATH)
kernel-ppc64le: user-ppc64le
	cd $(KERNEL64_DIR) && RUSTC_BOOTSTRAP=1 cargo build --release --target $(KERNEL_PPC64LE_TARGET).json -Zjson-target-spec \
	    -Zbuild-std=core,alloc,compiler_builtins -Zbuild-std-features=compiler-builtins-mem
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL_PPC64LE_ELF)

# The init boot's disk (k171-2): a virtio-blk-pci disk behind the PCI
# host bridge - the test disk every CPU's init boot has (its welcome,
# docs, the programs as signed packages), made from PowerPC64's
# programs and C programs as s390x-disk's, and hello as bin/diskhello
# (it exits 42), run from it at the shell with ls, cat, chello and cmem.
PPC64LE_USER_BIN  = user/target/ppc64le-cc/$(USER_PPC64LE_TARGET)/release
PPC64LE_INIT_DISK = $(BUILD_DIR)/ppc64le/taaj-disk.img
ppc64le-disk: DISK_PROGRAMS := $(filter-out debug stepee,$(DISK_PROGRAMS))
ppc64le-disk: user-ppc64le cprogs-ppc64le tfstool-rs
	@mkdir -p $(BUILD_DIR)/ppc64le
	$(call make-test-disk-from,$(PPC64LE_INIT_DISK),$(PPC64LE_USER_BIN),$(C_PPC64LE_BIN))
	@$(TFSTOOL_RS) put $(PPC64LE_INIT_DISK) bin/diskhello $(PPC64LE_USER_BIN)/hello > /dev/null
	@echo "ppc64le-disk: $(PPC64LE_INIT_DISK)"

ppc64le-test: kernel-ppc64le ppc64le-disk
ifneq ($(QEMU_PPC64),)
	QEMU=$(QEMU_PPC64) $(KERNEL64_DIR)/scripts/ppc64le-test.sh $(KERNEL_PPC64LE_ELF) $(BUILD_DIR)/ppc64le $(PPC64LE_INIT_DISK)
else
	@echo "qemu-system-ppc64 not found: the PowerPC64 kernel was built, its boots are not run (sudo apt install qemu-system-ppc)"
endif

# ARMv7-A (K175, k175-armv7-1): the 32-bit Arm kernel for QEMU's `virt`
# with a Cortex-A15 - LPAE, the 2/2 split, the GICv2 and the generic
# timer. Its programs: user/ for Rust's armv7a-none-eabihf (hard float,
# VFPv3), core and alloc from rust-src; crypto's audited C by the
# system's clang (LLVM 23 here is built without Arm), as RISC-V's. The
# kernel: armv7a-none-eabi (soft float), from rust-src too. QEMU loads
# the ELF file itself (-kernel): no image to make.
USER_ARMV7_TARGET   = armv7a-none-eabihf
USER_ARMV7_BINS    := $(filter-out kbd port gs,$(patsubst user/src/bin/%.rs,%,$(wildcard user/src/bin/*.rs)))
KERNEL_ARMV7_TARGET = armv7a-none-eabi
KERNEL_ARMV7_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_ARMV7_TARGET)/release/kernel64
ARMV7_QEMU          = qemu-system-arm -M virt,highmem=off -cpu cortex-a15 -m 1G -nographic -no-reboot

user-armv7 kernel-armv7: PATH := $(SYSTEM_PATH)
user-armv7: $(CRYPTO_C_DIR)/armv7/libtaaj_audited.a user-files-check
	cd user && $(USER_CARGO) build --release --target $(USER_ARMV7_TARGET) $(addprefix --bin ,$(USER_ARMV7_BINS))

# ARMv7-A's C library and C programs (k175-armv7-2): libc's Rust half
# for armv7a-none-eabihf and its C half - LIBC_C_X86's files, since
# ARM's long double is a double and musl's long double functions say
# so (LDBL_MANT_DIG 53) - put together as libc64's, in build/c-armv7.
# Hard float with a VFPv3-D16, A32 code, as the Rust programs' target.
# Then every C program compiled and linked against it (cprogs-armv7
# says how many link), and ctls again with its thread-local template 32
# bytes past a multiple of 64, as RISC-V's and i686's: the kernel embeds
# it, and the user check runs it - its thread-locals through TPIDRURO,
# which clang reads with `mrc p15, 0, rN, c13, c0, 3` for ARMv7.
C_ARMV7_BIN       = $(BUILD_DIR)/c-armv7
LIBC_ARMV7_RUST   = $(LIBC_DIR)/target/$(USER_ARMV7_TARGET)/release/libc.a
LIBC_C_ARMV7      = $(LIBC_C_X86)
# -mtp=cp15 said, not left to clang (K175, stack-night-5): clang 21 and
# later read TPIDRURO by `mrc` for ARMv7 by themselves, but clang 18 -
# MaK-WSL's 18.1.3 and Ubuntu 24.04's - calls __aeabi_read_tp, which
# nothing here defines, and ctls's link failed.
TAAJ_ARMV7_CFLAGS = --target=armv7a-none-eabihf -march=armv7-a -mfpu=vfpv3-d16 -mfloat-abi=hard -marm -mtp=cp15 \
                    -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding -fno-ident \
                    $(TAAJ_STACK_FLAGS) -fPIE \
                    -nostdlibinc -isystem $(LIBC_DIR)/include
TAAJ_ARMV7_LDFLAGS = $(TAAJ_A64_LDFLAGS)
# clang 23 has no strict floating-point exceptions for 32-bit Arm: it
# says so for LIBC_PART_FLAGS' -ffp-exception-behavior=strict and for
# musl's `#pragma STDC FENV_ACCESS ON` (fma.c), and compiles as without
# them. Said once here, not in every file's errors.
LIBC_ARMV7_FLAGS  = -Wno-unsupported-floating-point-opt -Wno-ignored-pragmas
cprogs-armv7: PATH := $(SYSTEM_PATH)
cprogs-armv7: $(CRYPTO_C_DIR)/armv7/libtaaj_audited.a
ifeq ($(HAVE_CC),yes)
	cd $(LIBC_DIR) && $(USER_CARGO) build --release --target $(USER_ARMV7_TARGET)
	@mkdir -p $(C_ARMV7_BIN)/lib/libm $(C_ARMV7_BIN)/lib/musl
	@if $(call libc-stale,$(C_ARMV7_BIN)/libc.a,$(LIBC_ARMV7_RUST)); then \
	    for part in $(LIBC_C_ARMV7); do \
	        clang $(TAAJ_ARMV7_CFLAGS) $(LIBC_PART_FLAGS) $(LIBC_ARMV7_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; esac) -c $(LIBC_DIR)/c/$$part.c -o $(C_ARMV7_BIN)/lib/$$part.o || exit 1; \
	    done && \
	    cp $(LIBC_ARMV7_RUST) $(C_ARMV7_BIN)/libc.a.new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE) $(C_ARMV7_BIN)/libc.a.new && \
	    ar rs $(C_ARMV7_BIN)/libc.a.new $(addprefix $(C_ARMV7_BIN)/lib/,$(addsuffix .o,$(LIBC_C_ARMV7))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(C_ARMV7_BIN)/libc.a.new && \
	    { $(call replace-if-changed,$(C_ARMV7_BIN)/libc.a); }; \
	else echo "  libc.a (ARMv7) is up to date"; fi
	@linked=0; for program in $(C_PROGRAMS); do \
	    clang $(TAAJ_ARMV7_CFLAGS) -c $(LIBC_DIR)/programs/$$program.c -o $(C_ARMV7_BIN)/$$program.o || exit 1; \
	    ld.lld $(TAAJ_ARMV7_LDFLAGS) $(C_ARMV7_BIN)/$$program.o $(C_ARMV7_BIN)/libc.a -o $(C_ARMV7_BIN)/$$program || exit 1; \
	    linked=$$((linked + 1)); \
	done; echo "cprogs-armv7: libc's C half ($(words $(LIBC_C_ARMV7)) files) and $$linked C programs built for ARMv7 in $(C_ARMV7_BIN)"
	sed 's/^    \.tdata :/    .tdata ALIGN(64) + 32 :/' user/user.ld > $(C_ARMV7_BIN)/ctls.ld
	@grep -q 'ALIGN(64) + 32' $(C_ARMV7_BIN)/ctls.ld
	clang $(TAAJ_ARMV7_CFLAGS) -DCTLS_OFFSET=32 -c $(LIBC_DIR)/programs/ctls.c -o $(C_ARMV7_BIN)/ctls.o
	@ld.lld $(filter-out -T user/user.ld,$(TAAJ_ARMV7_LDFLAGS)) -T $(C_ARMV7_BIN)/ctls.ld $(C_ARMV7_BIN)/ctls.o $(C_ARMV7_BIN)/libc.a -o $(C_ARMV7_BIN)/ctls 2>&1 \
	    | grep -v "is not a multiple of alignment" || true
	@test $(C_ARMV7_BIN)/ctls -nt $(C_ARMV7_BIN)/ctls.o || { echo "ctls: the link with its offset template failed"; exit 1; }
else
	@echo "Clang or lld not found: no C programs for ARMv7 (sudo apt install clang lld)"; exit 1
endif

kernel-armv7: user-armv7 cprogs-armv7
	cd $(KERNEL64_DIR) && RUSTC_BOOTSTRAP=1 cargo build --release -Zbuild-std=core,alloc \
	    -Zbuild-std-features=compiler-builtins-mem --target $(KERNEL_ARMV7_TARGET)
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL_ARMV7_ELF)

run-armv7: kernel-armv7
	$(ARMV7_QEMU) -kernel $(KERNEL_ARMV7_ELF)

# The ARMv7 kernel's boots, as i686-test's: one with `noinit` - the
# kernel's checks and the programs' (user mode, IPC, files, kill) - then
# switched off. scripts/armv7-test.sh says what it must print.
HAVE_ARM := $(shell command -v qemu-system-arm >/dev/null && echo yes)
armv7-test: kernel-armv7
ifeq ($(HAVE_ARM),yes)
	$(KERNEL64_DIR)/scripts/armv7-test.sh $(KERNEL_ARMV7_ELF) $(BUILD_DIR)/armv7
else
	@echo "qemu-system-arm not found: the ARMv7 kernel was built, its boots are not run (sudo apt install qemu-system-arm)"
endif

# RISC-V 32 (K175, k175-rv32-1): the 32-bit RISC-V kernel for QEMU's
# `virt` under OpenSBI (QEMU's own, fw_dynamic) - S-mode, Sv32 with the
# 2/2 split, the PLIC and the SBI's timer. Its programs: user/ for
# targets/riscv32gc-unknown-none-elf.json (k166-1's, ilp32d), core and
# alloc from rust-src; crypto's audited C by the system's clang, as
# RISC-V 64's. The kernel: targets/riscv32imac-unknown-none.json (soft
# float, as riscv64imac). Both say max-atomic-width 64: the 64-bit
# atomics are calls to locked ones (abi::atomic64 - the user's "RV32
# with locks"). QEMU loads the ELF file itself (-kernel), at 4 MiB into
# the RAM, where OpenSBI jumps.
USER_RV32_TARGET   = riscv32gc-unknown-none-elf
USER_RV32_BINS    := $(filter-out kbd port gs,$(patsubst user/src/bin/%.rs,%,$(wildcard user/src/bin/*.rs)))
KERNEL_RV32_TARGET = riscv32imac-unknown-none
KERNEL_RV32_ELF    = $(KERNEL64_DIR)/target/$(KERNEL_RV32_TARGET)/release/kernel64
RV32_QEMU          = qemu-system-riscv32 -M virt -m 1G -nographic -no-reboot

user-riscv32 kernel-riscv32: PATH := $(SYSTEM_PATH)
user-riscv32: $(CRYPTO_C_DIR)/riscv32/libtaaj_audited.a user-files-check
	cd user && $(USER_CARGO) build --release -Zjson-target-spec --target ../targets/$(USER_RV32_TARGET).json $(addprefix --bin ,$(USER_RV32_BINS))

kernel-riscv32: user-riscv32
	$(MAKE) --no-print-directory cprogs-riscv32 C_RV32_PROGRAMS=ctls
	cd $(KERNEL64_DIR) && RUSTC_BOOTSTRAP=1 cargo build --release -Zbuild-std=core,alloc \
	    -Zbuild-std-features=compiler-builtins-mem -Zjson-target-spec --target $(abspath targets/$(KERNEL_RV32_TARGET).json)
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(KERNEL_RV32_ELF)

run-riscv32: kernel-riscv32
	$(RV32_QEMU) -kernel $(KERNEL_RV32_ELF)

# The C library for RV32 (k175-rv32-2), as cprogs-riscv64's: libc's Rust
# half for targets/riscv32gc-unknown-none-elf.json (its own target
# directory, libc/target/riscv32), the C half - RISC-V 64's list: ilp32d's
# long double is IEEE quad there too, libm/ld128 - by the system's clang
# for rv32gc/ilp32d, put together as libc.a; then the C programs linked
# against it with user.ld, and ctls again with its thread-local template
# 32 bytes past a multiple of 64 (libc/programs/ctls.c says why). Into
# build/c-riscv32; the kernel embeds ctls (programs.rs), which
# kernel-riscv32 makes first. Every one of C_PROGRAMS by default:
# `make cprogs-riscv32` is the check that they all build for RV32.
RV32_CARGO        = CARGO_TARGET_DIR=target/riscv32 $(USER_CARGO)
C_RV32_BIN        = $(BUILD_DIR)/c-riscv32
LIBC_RV32_RUST    = $(LIBC_DIR)/target/riscv32/$(USER_RV32_TARGET)/release/libc.a
LIBC_C_RV32       = $(LIBC_C_A64)
C_RV32_PROGRAMS   = $(C_PROGRAMS) ctls
# -Wno-atomic-alignment: RV32 has no 8-byte atomic instruction, so C's
# 64-bit __atomic_* (signal.c's masks) are calls to __atomic_*_8 - the
# locked ones of the taaj crate libc is built on (user/src/lib.rs,
# abi::atomic64: the user's "RV32 with locks") - and clang says each
# is not lock-free.
TAAJ_RV32_CFLAGS  = --target=riscv32-unknown-elf -march=rv32gc -mabi=ilp32d -mcmodel=medany \
                    -std=c11 -O2 -Wall -Wextra -Werror -Wno-atomic-alignment -ffreestanding -fno-ident \
                    $(TAAJ_STACK_FLAGS) -fPIE \
                    -nostdlibinc -isystem $(LIBC_DIR)/include
TAAJ_RV32_LDFLAGS = $(TAAJ_A64_LDFLAGS)
cprogs-riscv32 cprogs-riscv32-locked: PATH := $(SYSTEM_PATH)
cprogs-riscv32:
	@mkdir -p $(C_RV32_BIN)
	@flock $(C_RV32_BIN)/.lock $(MAKE) --no-print-directory cprogs-riscv32-locked C_RV32_PROGRAMS="$(C_RV32_PROGRAMS)"

cprogs-riscv32-locked: $(CRYPTO_C_DIR)/riscv32/libtaaj_audited.a
ifeq ($(HAVE_CC),yes)
	cd $(LIBC_DIR) && $(RV32_CARGO) build --release -Zjson-target-spec --target ../targets/$(USER_RV32_TARGET).json
	@if $(call libc-stale,$(C_RV32_BIN)/libc.a,$(LIBC_RV32_RUST)); then \
	    mkdir -p $(C_RV32_BIN)/lib/libm/ld128 $(C_RV32_BIN)/lib/musl && \
	    for part in $(LIBC_C_RV32); do \
	        clang $(TAAJ_RV32_CFLAGS) $(LIBC_PART_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; libm/ld128/*) echo $(LIBC_LD128_FLAGS);; esac) -c $(LIBC_DIR)/c/$$part.c -o $(C_RV32_BIN)/lib/$$part.o || exit 1; \
	    done && \
	    cp $(LIBC_RV32_RUST) $(C_RV32_BIN)/libc.a.new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE) $(C_RV32_BIN)/libc.a.new && \
	    ar rs $(C_RV32_BIN)/libc.a.new $(addprefix $(C_RV32_BIN)/lib/,$(addsuffix .o,$(LIBC_C_RV32))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(C_RV32_BIN)/libc.a.new && \
	    { $(call replace-if-changed,$(C_RV32_BIN)/libc.a); }; \
	else echo "  libc.a (RISC-V 32) is up to date"; fi
	@for program in $(filter-out ctls,$(C_RV32_PROGRAMS)); do \
	    clang $(TAAJ_RV32_CFLAGS) -c $(LIBC_DIR)/programs/$$program.c -o $(C_RV32_BIN)/$$program.o || exit 1; \
	    ld.lld $(TAAJ_RV32_LDFLAGS) $(C_RV32_BIN)/$$program.o $(C_RV32_BIN)/libc.a -o $(C_RV32_BIN)/$$program || exit 1; \
	done
	@if echo " $(C_RV32_PROGRAMS) " | grep -q " ctls "; then \
	    sed 's/^    \.tdata :/    .tdata ALIGN(64) + 32 :/' user/user.ld > $(C_RV32_BIN)/ctls.ld && \
	    grep -q 'ALIGN(64) + 32' $(C_RV32_BIN)/ctls.ld && \
	    clang $(TAAJ_RV32_CFLAGS) -DCTLS_OFFSET=32 -c $(LIBC_DIR)/programs/ctls.c -o $(C_RV32_BIN)/ctls.o && \
	    ld.lld $(filter-out -T user/user.ld,$(TAAJ_RV32_LDFLAGS)) -T $(C_RV32_BIN)/ctls.ld $(C_RV32_BIN)/ctls.o $(C_RV32_BIN)/libc.a -o $(C_RV32_BIN)/ctls 2>&1 \
	        | grep -v "is not a multiple of alignment" || true; \
	    test $(C_RV32_BIN)/ctls -nt $(C_RV32_BIN)/ctls.o || { echo "ctls: the link with its offset template failed"; exit 1; }; \
	fi
	@echo "cprogs-riscv32: libc.a and $(words $(C_RV32_PROGRAMS)) C program(s) for RV32 in $(C_RV32_BIN)"
else
	@echo "Clang or lld not found: no C programs for RISC-V 32 (sudo apt install clang lld)"; exit 1
endif

# The RV32 kernel's boots, as armv7-test's: `noinit` - the kernel's
# checks and the programs' (user mode, IPC, files, kill) - then the SBI
# switches the machine off. scripts/riscv32-test.sh says what it must
# print.
HAVE_RISCV32 := $(shell command -v qemu-system-riscv32 >/dev/null && echo yes)
riscv32-test: kernel-riscv32
ifeq ($(HAVE_RISCV32),yes)
	$(KERNEL64_DIR)/scripts/riscv32-test.sh $(KERNEL_RV32_ELF) $(BUILD_DIR)/riscv32
else
	@echo "qemu-system-riscv32 not found: the RV32 kernel was built, its boots are not run (sudo apt install qemu-system-misc)"
endif

# PowerPC64 little-endian's programs (K171, k171-1): the user/ crate
# for a fifth CPU, built and not run - no kernel boots on it yet.
# Rust has no bare-metal PowerPC64 target ready-built (and none is
# installed), so the target is TheTaaJ's own,
# targets/powerpc64le-unknown-none.json (ELFv2, hard float), with core
# and alloc from the pinned toolchain's rust-src, as user/'s every build
# (build-std, user/.cargo/config.toml; RUSTC_BOOTSTRAP=1 is USER_CARGO's).
# crypto's audited C by the system's clang, as RISC-V's (host LLVM has
# X86 and AArch64 only). The same programs as AArch64's but the
# debugger's two (debug and stepee), whose per-CPU parts - a breakpoint
# instruction, register names, stepee's own _start - wait for the
# kernel's (K142 on PowerPC64). The C library is next (its _start, its
# thread pointer: r13, the per-CPU files).
USER_PPC64LE_TARGET = powerpc64le-unknown-none
USER_PPC64LE_BINS  := $(filter-out debug stepee,$(USER_A64_BINS))
PPC64LE_CARGO       = CARGO_TARGET_DIR=target/ppc64le-cc $(USER_CARGO)
user-ppc64le: PATH := $(SYSTEM_PATH)
user-ppc64le: $(CRYPTO_C_DIR)/ppc64le/libtaaj_audited.a user-files-check
	cd user && $(PPC64LE_CARGO) build --release --target ../targets/$(USER_PPC64LE_TARGET).json $(addprefix --bin ,$(USER_PPC64LE_BINS))

# s390x's programs (K172, k172-1): the sixth CPU, and the first
# big-endian one, built and not run - no kernel boots on it yet. As
# PowerPC64's: TheTaaJ's own target, targets/s390x-unknown-none.json
# (z10, hard float), core and alloc from rust-src, crypto's C by the
# system's clang. The same programs as PowerPC64's: not the debugger's
# two (debug, stepee), whose breakpoint, register names and _start are
# per CPU and wait for the kernel's half (K142 on s390x).
USER_S390X_TARGET = s390x-unknown-none
USER_S390X_BINS  := $(filter-out debug stepee,$(USER_A64_BINS))
S390X_CARGO       = CARGO_TARGET_DIR=target/s390x-cc $(USER_CARGO)
user-s390x: PATH := $(SYSTEM_PATH)
user-s390x: $(CRYPTO_C_DIR)/s390x/libtaaj_audited.a user-files-check
	cd user && $(S390X_CARGO) build --release --target ../targets/$(USER_S390X_TARGET).json $(addprefix --bin ,$(USER_S390X_BINS))

# s390x's C library and C programs (K172, k172-4), as RISC-V's: libc's
# Rust half built for targets/s390x-unknown-none.json (k166-1 gave it
# s390x's thread pointer, a0:a1), its C half compiled for z10 with
# long double IEEE's 128 bits in software (LIBM_LD128, as on AArch64
# and RISC-V), put together into build/c-s390x/libc.a, and every C
# program linked against it as AArch64's are (user.ld, a static PIE,
# segments 64 KiB apart).
# k172-6: S390X_MARCH=z13 builds the C half and the C programs for z13,
# whose code may use the vector registers (the kernel keeps v0-v31 where
# the machine has them; libc's signal entry too), in a directory of its
# own; `make s390x-test S390X_MARCH=z13` then runs the init boot, clib
# and its vector checks included, on that build. z10 by default: every
# s390x has what it needs.
S390X_MARCH     ?= z10
C_S390X_BIN      = $(BUILD_DIR)/c-s390x$(if $(filter-out z10,$(S390X_MARCH)),-$(S390X_MARCH))
LIBC_S390X_RUST  = $(LIBC_DIR)/target/s390x-cc/$(USER_S390X_TARGET)/release/libc.a
LIBC_C_S390X     = $(LIBC_C_A64)
C_S390X_PROGRAMS = $(C_A64_PROGRAMS)
TAAJ_S390X_CFLAGS = --target=s390x-unknown-none-elf -march=$(S390X_MARCH) \
                    -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding -fno-ident \
                    $(TAAJ_STACK_FLAGS) -fPIE \
                    -nostdlibinc -isystem $(LIBC_DIR)/include
TAAJ_S390X_LDFLAGS = $(TAAJ_A64_LDFLAGS)
cprogs-s390x: PATH := $(SYSTEM_PATH)
cprogs-s390x: $(CRYPTO_C_DIR)/s390x/libtaaj_audited.a
ifeq ($(HAVE_CC),yes)
	cd $(LIBC_DIR) && $(S390X_CARGO) build --release --target ../targets/$(USER_S390X_TARGET).json
	@mkdir -p $(C_S390X_BIN)
	@if $(call libc-stale,$(C_S390X_BIN)/libc.a,$(LIBC_S390X_RUST)); then \
	    mkdir -p $(C_S390X_BIN)/lib/libm/ld128 $(C_S390X_BIN)/lib/musl && \
	    for part in $(LIBC_C_S390X); do \
	        clang $(TAAJ_S390X_CFLAGS) $(LIBC_PART_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; libm/ld128/*) echo $(LIBC_LD128_FLAGS);; esac) -c $(LIBC_DIR)/c/$$part.c -o $(C_S390X_BIN)/lib/$$part.o || exit 1; \
	    done && \
	    cp $(LIBC_S390X_RUST) $(C_S390X_BIN)/libc.a.new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE) $(C_S390X_BIN)/libc.a.new && \
	    ar rs $(C_S390X_BIN)/libc.a.new $(addprefix $(C_S390X_BIN)/lib/,$(addsuffix .o,$(LIBC_C_S390X))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(C_S390X_BIN)/libc.a.new && \
	    { $(call replace-if-changed,$(C_S390X_BIN)/libc.a); }; \
	else echo "  libc.a (s390x) is up to date"; fi
	@for program in $(C_S390X_PROGRAMS); do \
	    echo "  CC      $$program.c (s390x)"; \
	    clang $(TAAJ_S390X_CFLAGS) -c $(LIBC_DIR)/programs/$$program.c -o $(C_S390X_BIN)/$$program.o || exit 1; \
	    ld.lld $(TAAJ_S390X_LDFLAGS) $(C_S390X_BIN)/$$program.o $(C_S390X_BIN)/libc.a -o $(C_S390X_BIN)/$$program || exit 1; \
	done
else
	@echo "Clang or lld not found: no C programs for s390x (sudo apt install clang lld)"
endif

# PowerPC64 little-endian's C library and C programs (K171, k171-2), as
# s390x's: libc's Rust half built for targets/powerpc64le-unknown-none.json
# (k166-1 gave it the thread pointer, r13), its C half compiled by the
# system's clang for ELFv2 with long double as double (-mlong-double-64,
# musl's and FreeBSD's choice on powerpc64: not IBM's pair of doubles,
# so musl's long double functions take their double paths and no ld128
# code is needed), put together into build/c-ppc64le/libc.a, and every
# C program linked against it as AArch64's are (user.ld, a static PIE,
# segments 64 KiB apart).
C_PPC64LE_BIN       = $(BUILD_DIR)/c-ppc64le
LIBC_PPC64LE_RUST   = $(LIBC_DIR)/target/ppc64le-cc/$(USER_PPC64LE_TARGET)/release/libc.a
LIBC_C_PPC64LE      = $(LIBC_C) $(addprefix libm/,$(LIBM_LD_X86))
C_PPC64LE_PROGRAMS  = $(C_A64_PROGRAMS)
TAAJ_PPC64LE_CFLAGS = --target=powerpc64le-unknown-none-elf -mlong-double-64 \
                      -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding -fno-ident \
                      $(TAAJ_STACK_FLAGS) -fPIE \
                      -nostdlibinc -isystem $(LIBC_DIR)/include
TAAJ_PPC64LE_LDFLAGS = $(TAAJ_A64_LDFLAGS)
cprogs-ppc64le: PATH := $(SYSTEM_PATH)
cprogs-ppc64le: $(CRYPTO_C_DIR)/ppc64le/libtaaj_audited.a
ifeq ($(HAVE_CC),yes)
	cd $(LIBC_DIR) && $(PPC64LE_CARGO) build --release --target ../targets/$(USER_PPC64LE_TARGET).json
	@mkdir -p $(C_PPC64LE_BIN)
	@if $(call libc-stale,$(C_PPC64LE_BIN)/libc.a,$(LIBC_PPC64LE_RUST)); then \
	    mkdir -p $(C_PPC64LE_BIN)/lib/libm/ld128 $(C_PPC64LE_BIN)/lib/musl && \
	    for part in $(LIBC_C_PPC64LE); do \
	        clang $(TAAJ_PPC64LE_CFLAGS) $(LIBC_PART_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; esac) -c $(LIBC_DIR)/c/$$part.c -o $(C_PPC64LE_BIN)/lib/$$part.o || exit 1; \
	    done && \
	    cp $(LIBC_PPC64LE_RUST) $(C_PPC64LE_BIN)/libc.a.new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE) $(C_PPC64LE_BIN)/libc.a.new && \
	    ar rs $(C_PPC64LE_BIN)/libc.a.new $(addprefix $(C_PPC64LE_BIN)/lib/,$(addsuffix .o,$(LIBC_C_PPC64LE))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(C_PPC64LE_BIN)/libc.a.new && \
	    { $(call replace-if-changed,$(C_PPC64LE_BIN)/libc.a); }; \
	else echo "  libc.a (ppc64le) is up to date"; fi
	@for program in $(C_PPC64LE_PROGRAMS); do \
	    echo "  CC      $$program.c (ppc64le)"; \
	    clang $(TAAJ_PPC64LE_CFLAGS) -c $(LIBC_DIR)/programs/$$program.c -o $(C_PPC64LE_BIN)/$$program.o || exit 1; \
	    ld.lld $(TAAJ_PPC64LE_LDFLAGS) $(C_PPC64LE_BIN)/$$program.o $(C_PPC64LE_BIN)/libc.a -o $(C_PPC64LE_BIN)/$$program || exit 1; \
	done
else
	@echo "Clang or lld not found: no C programs for PowerPC64 (sudo apt install clang lld)"
endif

# MIPS64 little-endian's programs (K173, k173-1): built and not run.
# The n64 ABI, MIPS64 release 2 (targets/mips64el-unknown-none.json),
# core and alloc from rust-src, crypto's C by the system's clang. The
# same programs as PowerPC64's: not the debugger's two.
USER_MIPS64EL_TARGET = mips64el-unknown-none
USER_MIPS64EL_BINS  := $(filter-out debug stepee,$(USER_A64_BINS))
MIPS64EL_CARGO       = CARGO_TARGET_DIR=target/mips64el-cc $(USER_CARGO)
user-mips64el: PATH := $(SYSTEM_PATH)
user-mips64el: $(CRYPTO_C_DIR)/mips64el/libtaaj_audited.a user-files-check
	cd user && $(MIPS64EL_CARGO) build --release --target ../targets/$(USER_MIPS64EL_TARGET).json $(addprefix --bin ,$(USER_MIPS64EL_BINS))

# SPARC64's programs (K173, k173-2): built and not run. SPARC V9,
# big-endian (targets/sparc64-unknown-none.json), core and alloc from
# rust-src, crypto's C by the system's clang. Linked for a fixed
# address, not as PIEs: lld has no dynamic relocations for SPARC
# (user/.cargo/config.toml says more). The same programs as PowerPC64's:
# not the debugger's two.
USER_SPARC64_TARGET = sparc64-unknown-none
USER_SPARC64_BINS  := $(filter-out debug stepee,$(USER_A64_BINS))
SPARC64_CARGO       = CARGO_TARGET_DIR=target/sparc64-cc $(USER_CARGO)
user-sparc64: PATH := $(SYSTEM_PATH)
user-sparc64: $(CRYPTO_C_DIR)/sparc64/libtaaj_audited.a user-files-check
	cd user && $(SPARC64_CARGO) build --release --target ../targets/$(USER_SPARC64_TARGET).json $(addprefix --bin ,$(USER_SPARC64_BINS))

# MIPS64's and SPARC64's C library and C programs (K173, k173-7), as
# s390x's (k172-4): libc's Rust half built for each CPU's programs'
# target, its C half by the system's clang with the same flags as
# crypto's C (tools/crypto-c.sh) - long double IEEE's 128 bits in
# software on both (LIBM_LD128: little-endian on MIPS64's n64,
# big-endian on SPARC64) - and every C program linked against it.
# MIPS64's are static PIEs, as its Rust programs, with user-mips.ld's
# GOT section before user.ld; SPARC64's are linked at user.ld's 4 MiB
# (lld makes no SPARC PIE), as its Rust programs. clang has no strict
# FP exception behaviour for either CPU (LIBC_PART_FLAGS asks for it,
# and libm's fma.c for FENV_ACCESS): it warns and compiles as it would
# without, which is allowed once here rather than failing the build -
# the order of the FP operations and fenv's calls is the optimiser's.
C_MIPS64EL_BIN      = $(BUILD_DIR)/c-mips64el
LIBC_MIPS64EL_RUST  = $(LIBC_DIR)/target/mips64el-cc/$(USER_MIPS64EL_TARGET)/release/libc.a
TAAJ_MIPS64EL_CFLAGS = --target=mips64el-unknown-none-elf -mabi=64 -march=mips64r2 -mxgot \
                    -std=c11 -O2 -Wall -Wextra -Werror -Wno-unsupported-floating-point-opt -Wno-ignored-pragmas -ffreestanding -fno-ident \
                    $(TAAJ_STACK_FLAGS) -fPIE \
                    -nostdlibinc -isystem $(LIBC_DIR)/include
TAAJ_MIPS64EL_LDFLAGS = -T user/user-mips.ld $(TAAJ_A64_LDFLAGS)
C_SPARC64_BIN       = $(BUILD_DIR)/c-sparc64
LIBC_SPARC64_RUST   = $(LIBC_DIR)/target/sparc64-cc/$(USER_SPARC64_TARGET)/release/libc.a
TAAJ_SPARC64_CFLAGS = --target=sparcv9-unknown-none-elf -mcmodel=medlow \
                    -std=c11 -O2 -Wall -Wextra -Werror -Wno-unsupported-floating-point-opt -Wno-ignored-pragmas -ffreestanding -fno-ident \
                    $(TAAJ_STACK_FLAGS) -fno-pie \
                    -nostdlibinc -isystem $(LIBC_DIR)/include
TAAJ_SPARC64_LDFLAGS = $(TAAJ_FIXED_LDFLAGS) -z text -z max-page-size=4096 $(TAAJ_A64_SEGMENTS)

# cprogs-for KIND CARGO TARGET BIN RUSTLIB CFLAGS LDFLAGS: the recipe.
define cprogs-for
	cd $(LIBC_DIR) && $(2) build --release --target ../targets/$(3).json
	@mkdir -p $(4)
	@if $(call libc-stale,$(4)/libc.a,$(5)); then \
	    mkdir -p $(4)/lib/libm/ld128 $(4)/lib/musl && \
	    for part in $(LIBC_C_A64); do \
	        clang $(6) $(LIBC_PART_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; libm/ld128/*) echo $(LIBC_LD128_FLAGS);; esac) -c $(LIBC_DIR)/c/$$part.c -o $(4)/lib/$$part.o || exit 1; \
	    done && \
	    cp $(5) $(4)/libc.a.new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE) $(4)/libc.a.new && \
	    ar rs $(4)/libc.a.new $(addprefix $(4)/lib/,$(addsuffix .o,$(LIBC_C_A64))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(4)/libc.a.new && \
	    { $(call replace-if-changed,$(4)/libc.a); }; \
	else echo "  libc.a ($(1)) is up to date"; fi
	@for program in $(C_A64_PROGRAMS); do \
	    echo "  CC      $$program.c ($(1))"; \
	    clang $(6) -c $(LIBC_DIR)/programs/$$program.c -o $(4)/$$program.o || exit 1; \
	    ld.lld $(7) $(4)/$$program.o $(4)/libc.a -o $(4)/$$program || exit 1; \
	done
endef

cprogs-mips64el: PATH := $(SYSTEM_PATH)
cprogs-mips64el: $(CRYPTO_C_DIR)/mips64el/libtaaj_audited.a
ifeq ($(HAVE_CC),yes)
	$(call cprogs-for,mips64el,$(MIPS64EL_CARGO),$(USER_MIPS64EL_TARGET),$(C_MIPS64EL_BIN),$(LIBC_MIPS64EL_RUST),$(TAAJ_MIPS64EL_CFLAGS),$(TAAJ_MIPS64EL_LDFLAGS))
else
	@echo "Clang or lld not found: no C programs for MIPS64 (sudo apt install clang lld)"
endif

cprogs-sparc64: PATH := $(SYSTEM_PATH)
cprogs-sparc64: $(CRYPTO_C_DIR)/sparc64/libtaaj_audited.a
ifeq ($(HAVE_CC),yes)
	$(call cprogs-for,sparc64,$(SPARC64_CARGO),$(USER_SPARC64_TARGET),$(C_SPARC64_BIN),$(LIBC_SPARC64_RUST),$(TAAJ_SPARC64_CFLAGS),$(TAAJ_SPARC64_LDFLAGS))
else
	@echo "Clang or lld not found: no C programs for SPARC64 (sudo apt install clang lld)"
endif

# The test disks (k173-7), as s390x's (make-test-disk-from): every
# program a package, built for the CPU, the C programs with its libc -
# but the debugger's two, not built for either - and, as k173-5/-6's
# disks had, bin/diskhello (hello, which exits 42) put unsigned. 64 MiB,
# twice the PC's: MIPS64's and SPARC64's code is bigger, and the PC's
# 32 MiB ran out at wifi.
MIPS64EL_DISK_BLOCKS = 16384
SPARC64_DISK_BLOCKS  = 16384
MIPS64EL_USER_BIN = user/target/mips64el-cc/$(USER_MIPS64EL_TARGET)/release
MIPS64EL_DISK     = $(BUILD_DIR)/mips64el/taaj-disk.img
mips64el-disk: DISK_PROGRAMS := $(filter-out debug stepee,$(DISK_PROGRAMS))
mips64el-disk: user-mips64el cprogs-mips64el tfstool-rs
	@mkdir -p $(BUILD_DIR)/mips64el
	$(call make-test-disk-from,$(MIPS64EL_DISK),$(MIPS64EL_USER_BIN),$(C_MIPS64EL_BIN),$(MIPS64EL_DISK_BLOCKS))
	@$(TFSTOOL_RS) put $(MIPS64EL_DISK) bin/diskhello $(MIPS64EL_USER_BIN)/hello > /dev/null
	@echo "mips64el-disk: $(MIPS64EL_DISK)"

SPARC64_USER_BIN = user/target/sparc64-cc/$(USER_SPARC64_TARGET)/release
SPARC64_DISK     = $(BUILD_DIR)/sparc64/taaj-disk.img
sparc64-disk: DISK_PROGRAMS := $(filter-out debug stepee,$(DISK_PROGRAMS))
sparc64-disk: user-sparc64 cprogs-sparc64 tfstool-rs
	@mkdir -p $(BUILD_DIR)/sparc64
	$(call make-test-disk-from,$(SPARC64_DISK),$(SPARC64_USER_BIN),$(C_SPARC64_BIN),$(SPARC64_DISK_BLOCKS))
	@$(TFSTOOL_RS) put $(SPARC64_DISK) bin/diskhello $(SPARC64_USER_BIN)/hello > /dev/null
	@echo "sparc64-disk: $(SPARC64_DISK)"

# K166: libc's per-CPU files for every Tier 1-3 CPU. percpu-test builds
# setjmp.c and fenv.c with tools/percpu-test.c for each CPU and runs it
# on QEMU as a bare machine where qemu-system-* is installed for it
# (AArch64, ARMv7-A, RISC-V 64 and 32, LoongArch64 here: setjmp and
# longjmp keep every callee-saved register, the four rounding modes
# round, the flags are raised, tested and cleared, fegetenv/fesetenv);
# the others are built (every instruction assembled for its CPU). About
# ten seconds. libc-percpu-check builds libc's Rust half - the thread
# pointer (threads.rs) - for the CPUs whose taaj library builds: the
# PowerPC64s, s390x, MIPS64 and SPARC64. LoongArch64's is built whole
# by cprogs-loongarch64 since its system call came (k170-loong-1).
# ARMv7-A and RISC-V 32 are left out as K166 left them, waiting then
# for their system call (taaj::syscall6: K175) and RISC-V 32 for 64-bit
# atomics in abi (K175). The system's clang, as
# the other new CPUs' (its LLVM has every target), until
# HOST_LLVM_NAME=llvm-23.1.5-all is the default.
PERCPU_CPUS = x86_64 aarch64 riscv64 i686 riscv32 loongarch64 armv7 ppc64le ppc64 s390x mips64el sparc64
LIBC_PERCPU_TARGETS = powerpc64le-unknown-none:ppc64le powerpc64-unknown-none:ppc64 s390x-unknown-none:s390x \
                      mips64el-unknown-none:mips64el sparc64-unknown-none:sparc64
percpu-test libc-percpu-check: PATH := $(SYSTEM_PATH)
percpu-test:
	@for cpu in $(PERCPU_CPUS); do sh tools/percpu-test.sh $$cpu $(BUILD_DIR)/percpu/$$cpu || exit 1; done
	@echo "percpu-test passed"

libc-percpu-check: $(foreach t,$(LIBC_PERCPU_TARGETS),$(CRYPTO_C_DIR)/$(lastword $(subst :, ,$(t)))/libtaaj_audited.a)
	@for pair in $(LIBC_PERCPU_TARGETS); do \
	    target=$$(echo $$pair | cut -d: -f1); \
	    echo "  CARGO   libc's Rust half for $$target"; \
	    (cd $(LIBC_DIR) && $(USER_CARGO) build --release --offline -q -Zjson-target-spec \
	        --target ../targets/$$target.json --target-dir $(abspath $(BUILD_DIR)/libc-percpu-check)) || exit 1; \
	done
	@echo "libc-percpu-check: libc's Rust half built for $(foreach t,$(LIBC_PERCPU_TARGETS),$(lastword $(subst :, ,$(t))))"

# RISC-V's disk (K169, rv-disk-1): AArch64's test disk made for the
# third CPU - every program a package (make-test-disk-from), built for
# RISC-V, and the apps and the fonts for the screen - 128 MiB, made
# afresh each time. Asked for by name only (riscv64-disk,
# riscv64-disk-test, run-riscv64, run-riscv64-screen): not on `make`'s
# default path, since building every program for RISC-V would slow the
# other CPUs' builds. In test64 since rv-tests-1 (K169, 2026-12-16): the
# RISC-V branches are all merged, and a port that no regular test boots
# breaks without anyone seeing. The disk is built once, in
# TEST64_SHARED (84 s on MaK-WSL; 6 s when nothing changed), and each
# test boots a copy of it, so the two can run side by side.
RV64_USER_BIN = user/target/riscv64-cc/$(USER_RV64_TARGET)/release
RV64_DISK     = $(BUILD_DIR)/riscv64/taaj-disk.img
riscv64-disk: user-riscv64 cprogs-riscv64 tfstool-rs $(IPADIC_WORDS)
	@mkdir -p $(BUILD_DIR)/riscv64
	$(call make-test-disk-from,$(RV64_DISK),$(RV64_USER_BIN),$(C_RV64_BIN),$(RUN_DISK_BLOCKS),$(APP_PROGRAMS))
	@TFSTOOL=$(TFSTOOL_RS) tools/put-fonts.sh $(RV64_DISK)
	@echo "riscv64-disk: $(RV64_DISK)"

riscv64-disk-test: kernel-riscv64 riscv64-disk
ifeq ($(HAVE_RV64),yes)
	$(KERNEL64_DIR)/scripts/riscv64-disk-test.sh $(KERNEL_RV64_IMAGE) $(RV64_DISK)
else
	@echo "qemu-system-riscv64 not found: the RISC-V disk was made, its boots are not run"
endif

# The AIA and PCI on RISC-V (rv-aia-1): `virt,aia=aplic-imsic` with
# the disk on NVMe and a virtio network card on PCI. By name only, as
# riscv64-disk-test. IOMMU=1 boots it behind the RISC-V IOMMU on the
# system bus (rv-iommu-1), IOMMU=pci behind the same as a PCI function
# (rv-iommu-2).
riscv64-pci-test: kernel-riscv64 riscv64-disk
ifeq ($(HAVE_RV64),yes)
	$(KERNEL64_DIR)/scripts/riscv64-pci-test.sh $(KERNEL_RV64_IMAGE) $(RV64_DISK)
else
	@echo "qemu-system-riscv64 not found: the RISC-V kernel and disk were made, the PCI boot is not run"
endif

# The same on a board whose PCI bridge's devices do not see the caches
# (k206-1, K206): the tree's bridge says "dma-noncoherent", the CPU has
# Svpbmt and Zicbom - NVMe's and the network card's DMA memory uncached,
# the virtio card's syncs through cbo.clean and cbo.flush.
riscv64-noncoherent-test: kernel-riscv64 riscv64-disk
ifeq ($(HAVE_RV64),yes)
	NONCOHERENT=1 $(KERNEL64_DIR)/scripts/riscv64-pci-test.sh $(KERNEL_RV64_IMAGE) $(RV64_DISK)
else
	@echo "qemu-system-riscv64 not found: the RISC-V kernel and disk were made, the non-coherent boot is not run"
endif

# RISC-V on the network (K169, k169-1): a virtio-net-device in memory,
# its interrupt through the PLIC - wired to wire.py (niccheck, the
# driver restarted, then nobody on the wire), and on QEMU's own network
# (DHCP, httpd fetched by http-host.py: 22 connections, 1 MiB byte for
# byte). What aarch64-net-test and aarch64-http-test ask of AArch64
# (kernel64/scripts/riscv64-net-test.sh). The disk: riscv64-disk with
# the site and the big file put in (make-http-disk). By name only, for
# now: joining TEST64_PARTS is the next step.
NET_RV64_LOG = $(BUILD_DIR)/riscv64/net.log
riscv64-net-test: kernel-riscv64 riscv64-disk
ifeq ($(HAVE_RV64),yes)
	@cp $(RV64_DISK) $(NET_RV64_LOG).disk
	$(call make-http-disk,$(NET_RV64_LOG).disk)
	$(KERNEL64_DIR)/scripts/riscv64-net-test.sh $(KERNEL_RV64_IMAGE) $(NET_RV64_LOG).disk $(NET_RV64_LOG) $(SITE_DIR) $(NET_RV64_LOG).disk.big
	@rm -f $(NET_RV64_LOG).disk $(NET_RV64_LOG).disk.big
else
	@echo "qemu-system-riscv64 not found: the RISC-V kernel and disk were made, the network boots are not run"
endif

# The kernel's log over the network on RISC-V (K225, k225-rest-1): a
# virtio-net-device in one of `virt`'s places kept by the kernel, its log
# to the host as UDP, the boot's first lines too; init's network on a
# second card. Both of the places' interfaces (scripts/riscv64-netdebug-
# test.sh). By name only, as riscv64-net-test.
NETDEBUG_RV64_LOG = $(BUILD_DIR)/riscv64/netdebug.log
riscv64-netdebug-test: kernel-riscv64 riscv64-disk
ifeq ($(HAVE_RV64),yes)
	$(KERNEL64_DIR)/scripts/riscv64-netdebug-test.sh $(KERNEL_RV64_IMAGE) $(RV64_DISK) $(NETDEBUG_RV64_LOG)
	@echo "riscv64-netdebug-test passed"
else
	@echo "qemu-system-riscv64 not found: the RISC-V kernel and disk were made, the network boots are not run"
endif

# As run-aarch64 and run-aarch64-screen, on RISC-V's `virt`, with its disk
# and (k169-1) a network card on QEMU's own network, for M9's "the shell,
# files and the network".
RUN_RV64_DEVICES = -drive file=$(RV64_DISK),if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 \
    -netdev user,id=n0 -device virtio-net-device,netdev=n0
run-riscv64: kernel-riscv64 riscv64-disk
	@echo "(to leave QEMU: Ctrl+A, then X)"
	qemu-system-riscv64 -M virt -smp 4 -m $(RUN_MEMORY) -nographic -kernel $(KERNEL_RV64_IMAGE) $(RUN_RV64_DEVICES)
run-riscv64-screen: kernel-riscv64 riscv64-disk
	qemu-system-riscv64 -M virt -smp 4 -m $(RUN_MEMORY) -serial stdio -kernel $(KERNEL_RV64_IMAGE) \
	    -device ramfb -device virtio-keyboard-device -device virtio-tablet-device $(RUN_RV64_DEVICES)

# RISC-V 64's programs (K169, user-riscv64-1): the user/ crate and the C
# library for the third CPU, hard float as the other two (hardfloat-1):
# rv64gc, the lp64d ABI - doubles in fa0-fa7, long double IEEE's 128
# bits in software, as on AArch64. The same programs as AArch64's, and
# the same link (a static PIE for Rust, C at 4 MiB, segments 64 KiB
# apart). The RISC-V kernel embeds its first ones (kernel-riscv64).
USER_RV64_TARGET = riscv64gc-unknown-none-elf
USER_RV64_BINS  := $(USER_A64_BINS)
# In a target directory of their own (target/riscv64-cc, in user/ and
# libc/): before crypto/build.rs knew RISC-V (user-riscv64-1), a build
# for it compiled crypto's C for the host, and cargo - which does not
# see a build script's output go wrong - would take that again. Nothing
# made before the arm is in these directories. (The build script went in
# buildrs-1: crypto's C is build/crypto-c/riscv64 now.)
RV64_CARGO     = CARGO_TARGET_DIR=target/riscv64-cc $(USER_CARGO)
user-riscv64: $(CRYPTO_C_DIR)/riscv64/libtaaj_audited.a user-files-check
	cd user && $(RV64_CARGO) build --release --target $(USER_RV64_TARGET) $(addprefix --bin ,$(USER_RV64_BINS))

C_RV64_BIN      = $(BUILD_DIR)/c-riscv64
LIBC_RV64_RUST  = $(LIBC_DIR)/target/riscv64-cc/$(USER_RV64_TARGET)/release/libc.a
LIBC_C_RV64     = $(LIBC_C_A64)
# ctls: the C library's thread-locals checked by exit code (K169's first
# programs, embedded in the RISC-V kernel); written for any CPU.
C_RV64_PROGRAMS = $(C_A64_PROGRAMS) ctls
# medany: code and data anywhere within 2 GiB of each other - the
# model the Rust half is compiled for; clang's default (medlow) would
# also hold for programs at 4 MiB, but not for one placed higher.
TAAJ_RV64_CFLAGS = --target=riscv64-unknown-elf -march=rv64gc -mabi=lp64d -mcmodel=medany \
                   -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding \
                   $(TAAJ_STACK_FLAGS) -fPIE \
                   -nostdlibinc -isystem $(LIBC_DIR)/include
TAAJ_RV64_LDFLAGS = $(TAAJ_A64_LDFLAGS)
# One at a time: kernel-riscv64 makes ctls with a make of its own, which
# knows nothing of the cprogs-riscv64 that riscv64-disk or unsafe-check may
# be at in the same `make -j` - the two wrote and moved the same
# libc.a.new (m1-fixes-1: "No such file or directory", test64 of
# 2026-12-14). The lock is the directory's, so other trees do not wait.
cprogs-riscv64:
	@mkdir -p $(C_RV64_BIN)
	@flock $(C_RV64_BIN)/.lock $(MAKE) --no-print-directory cprogs-riscv64-locked C_RV64_PROGRAMS="$(C_RV64_PROGRAMS)"

cprogs-riscv64-locked: $(CRYPTO_C_DIR)/riscv64/libtaaj_audited.a
ifeq ($(HAVE_CC),yes)
	cd $(LIBC_DIR) && $(RV64_CARGO) build --release --target $(USER_RV64_TARGET)
	@if $(call libc-stale,$(C_RV64_BIN)/libc.a,$(LIBC_RV64_RUST)); then \
	    mkdir -p $(C_RV64_BIN)/lib/libm/ld128 $(C_RV64_BIN)/lib/musl && \
	    for part in $(LIBC_C_RV64); do \
	        clang $(TAAJ_RV64_CFLAGS) $(LIBC_PART_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; libm/ld128/*) echo $(LIBC_LD128_FLAGS);; esac) -c $(LIBC_DIR)/c/$$part.c -o $(C_RV64_BIN)/lib/$$part.o || exit 1; \
	    done && \
	    cp $(LIBC_RV64_RUST) $(C_RV64_BIN)/libc.a.new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE) $(C_RV64_BIN)/libc.a.new && \
	    ar rs $(C_RV64_BIN)/libc.a.new $(addprefix $(C_RV64_BIN)/lib/,$(addsuffix .o,$(LIBC_C_RV64))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(C_RV64_BIN)/libc.a.new && \
	    { $(call replace-if-changed,$(C_RV64_BIN)/libc.a); }; \
	else echo "  libc.a (RISC-V 64) is up to date"; fi
	@for program in $(C_RV64_PROGRAMS); do \
	    echo "  CC      $$program.c (RISC-V 64)"; \
	    clang $(TAAJ_RV64_CFLAGS) -c $(LIBC_DIR)/programs/$$program.c -o $(C_RV64_BIN)/$$program.o || exit 1; \
	    ld.lld $(TAAJ_RV64_LDFLAGS) $(C_RV64_BIN)/$$program.o $(C_RV64_BIN)/libc.a -o $(C_RV64_BIN)/$$program || exit 1; \
	done
	@# ctls again, its thread-local template 32 bytes past a multiple of
	@# 64 (libc/programs/ctls.c says why): the linker would otherwise
	@# put it on its alignment. lld says so, as it should ("not a
	@# multiple of alignment"); that warning is the point here.
	@if echo " $(C_RV64_PROGRAMS) " | grep -q " ctls "; then \
	    sed 's/^    \.tdata :/    .tdata ALIGN(64) + 32 :/' user/user.ld > $(C_RV64_BIN)/ctls.ld && \
	    grep -q 'ALIGN(64) + 32' $(C_RV64_BIN)/ctls.ld && \
	    clang $(TAAJ_RV64_CFLAGS) -DCTLS_OFFSET=32 -c $(LIBC_DIR)/programs/ctls.c -o $(C_RV64_BIN)/ctls.o && \
	    ld.lld $(filter-out -T user/user.ld,$(TAAJ_RV64_LDFLAGS)) -T $(C_RV64_BIN)/ctls.ld $(C_RV64_BIN)/ctls.o $(C_RV64_BIN)/libc.a -o $(C_RV64_BIN)/ctls 2>&1 \
	        | grep -v "is not a multiple of alignment" || true; \
	    test $(C_RV64_BIN)/ctls -nt $(C_RV64_BIN)/ctls.o || { echo "ctls: the link with its offset template failed"; exit 1; }; \
	fi
else
	@echo "Clang or lld not found: no C programs for RISC-V 64 (sudo apt install clang lld)"
endif

# LoongArch64's programs (K170, k170-loong-1): the user/ crate and the
# C library for the fourth CPU, as RISC-V 64's - hard float (lp64d:
# doubles in fa0-fa7, long double IEEE's 128 bits in software), no LSX
# or LASX vectors. Rust's loongarch64-unknown-none, with core and alloc
# from rust-src (no rustup target: the build-std every user/ build
# does). crypto's C and libc's C by the system's clang, as RISC-V's
# (host LLVM has X86 and AArch64 only). The same programs as AArch64's
# but the debugger's two (debug and stepee), whose breakpoint, register
# names and stepee's own _start are per CPU and wait for the kernel's
# debugger on LoongArch (STEP answers UnknownCall there). The
# LoongArch kernel embeds them (kernel-loongarch64).
USER_LA64_TARGET = loongarch64-unknown-none
USER_LA64_BINS  := $(filter-out debug stepee,$(USER_A64_BINS))
LA64_CARGO       = CARGO_TARGET_DIR=target/loongarch64-cc $(USER_CARGO)
user-loongarch64 cprogs-loongarch64 cprogs-loongarch64-locked: PATH := $(SYSTEM_PATH)
user-loongarch64: $(CRYPTO_C_DIR)/loongarch64/libtaaj_audited.a user-files-check
	cd user && $(LA64_CARGO) build --release --target $(USER_LA64_TARGET) $(addprefix --bin ,$(USER_LA64_BINS))

C_LA64_BIN      = $(BUILD_DIR)/c-loongarch64
LIBC_LA64_RUST  = $(LIBC_DIR)/target/loongarch64-cc/$(USER_LA64_TARGET)/release/libc.a
LIBC_C_LA64     = $(LIBC_C_A64)
# ctls as on RISC-V: the C library's thread-locals, checked by exit
# code, embedded in the kernel for its boot's checks.
C_LA64_PROGRAMS = $(C_A64_PROGRAMS) ctls
# -march=loongarch64: the base ISA with its FPU, no LSX - the programs'
# (Rust's "-lsx"), so that no C code touches a register the kernel
# does not keep. clang's default code model, "normal": code and data
# within 2 GiB of each other, as the Rust half's "medium". clang has no
# strict FP exception behaviour for LoongArch (LIBC_PART_FLAGS asks for
# it, and libm's fma.c for FENV_ACCESS): it warns and compiles as it
# would without, allowed once here as for MIPS64 and SPARC64 - the
# order of the FP operations and fenv's calls is the optimiser's.
TAAJ_LA64_CFLAGS = --target=loongarch64-unknown-none-elf -march=loongarch64 -mabi=lp64d \
                   -std=c11 -O2 -Wall -Wextra -Werror -Wno-unsupported-floating-point-opt -Wno-ignored-pragmas -ffreestanding -fno-ident \
                   $(TAAJ_STACK_FLAGS) -fPIE \
                   -nostdlibinc -isystem $(LIBC_DIR)/include
TAAJ_LA64_LDFLAGS = $(TAAJ_A64_LDFLAGS)
# One at a time, as cprogs-riscv64: kernel-loongarch64 makes ctls with
# a make of its own.
cprogs-loongarch64:
	@mkdir -p $(C_LA64_BIN)
	@flock $(C_LA64_BIN)/.lock $(MAKE) --no-print-directory cprogs-loongarch64-locked C_LA64_PROGRAMS="$(C_LA64_PROGRAMS)"

cprogs-loongarch64-locked: $(CRYPTO_C_DIR)/loongarch64/libtaaj_audited.a
ifeq ($(HAVE_CC),yes)
	cd $(LIBC_DIR) && $(LA64_CARGO) build --release --target $(USER_LA64_TARGET)
	@if $(call libc-stale,$(C_LA64_BIN)/libc.a,$(LIBC_LA64_RUST)); then \
	    mkdir -p $(C_LA64_BIN)/lib/libm/ld128 $(C_LA64_BIN)/lib/musl && \
	    for part in $(LIBC_C_LA64); do \
	        clang $(TAAJ_LA64_CFLAGS) $(LIBC_PART_FLAGS) $$(case $$part in musl/*) echo $(LIBC_MUSL_FLAGS);; libm/ld128/*) echo $(LIBC_LD128_FLAGS);; esac) -c $(LIBC_DIR)/c/$$part.c -o $(C_LA64_BIN)/lib/$$part.o || exit 1; \
	    done && \
	    cp $(LIBC_LA64_RUST) $(C_LA64_BIN)/libc.a.new && \
	    $(LLVM_OBJCOPY) --strip-debug $(LIBC_RUST_PRIVATE) $(C_LA64_BIN)/libc.a.new && \
	    ar rs $(C_LA64_BIN)/libc.a.new $(addprefix $(C_LA64_BIN)/lib/,$(addsuffix .o,$(LIBC_C_LA64))) && \
	    python3 -I tools/thin-archive.py $(LLVM_NM) $(LLVM_AR) $(C_LA64_BIN)/libc.a.new && \
	    { $(call replace-if-changed,$(C_LA64_BIN)/libc.a); }; \
	else echo "  libc.a (LoongArch64) is up to date"; fi
	@for program in $(C_LA64_PROGRAMS); do \
	    echo "  CC      $$program.c (LoongArch64)"; \
	    clang $(TAAJ_LA64_CFLAGS) -c $(LIBC_DIR)/programs/$$program.c -o $(C_LA64_BIN)/$$program.o || exit 1; \
	    ld.lld $(TAAJ_LA64_LDFLAGS) $(C_LA64_BIN)/$$program.o $(C_LA64_BIN)/libc.a -o $(C_LA64_BIN)/$$program || exit 1; \
	done
	@# ctls again, its thread-local template 32 bytes past a multiple
	@# of 64, as RISC-V's (libc/programs/ctls.c says why).
	@if echo " $(C_LA64_PROGRAMS) " | grep -q " ctls "; then \
	    sed 's/^    \.tdata :/    .tdata ALIGN(64) + 32 :/' user/user.ld > $(C_LA64_BIN)/ctls.ld && \
	    grep -q 'ALIGN(64) + 32' $(C_LA64_BIN)/ctls.ld && \
	    clang $(TAAJ_LA64_CFLAGS) -DCTLS_OFFSET=32 -c $(LIBC_DIR)/programs/ctls.c -o $(C_LA64_BIN)/ctls.o && \
	    ld.lld $(filter-out -T user/user.ld,$(TAAJ_LA64_LDFLAGS)) -T $(C_LA64_BIN)/ctls.ld $(C_LA64_BIN)/ctls.o $(C_LA64_BIN)/libc.a -o $(C_LA64_BIN)/ctls 2>&1 \
	        | grep -v "is not a multiple of alignment" || true; \
	    test $(C_LA64_BIN)/ctls -nt $(C_LA64_BIN)/ctls.o || { echo "ctls: the link with its offset template failed"; exit 1; }; \
	fi
else
	@echo "Clang or lld not found: no C programs for LoongArch64 (sudo apt install clang lld)"
endif

# The whole system on AArch64, used: the disk the PC's boot test gets
# (with the programs compiled for this CPU), the keys the PC's test
# types (as the bytes a terminal sends for them), and the PC's own
# check of what came of it (which knows the few lines that name the
# PC's own drivers). Four CPUs, as on the PC: the check wants four
# programs to have run at once.
A64_KEYS_LOG    = $(BUILD_DIR)/aarch64/keys.log
# The second boot of that test: one CPU, and a program that never gives
# it up of its own accord. What the shell then says must still reach
# the terminal - the kernel writes programs' output when the CPU is
# idle, and here it never is (console.rs: the timer writes too).
A64_BUSY_LOG    = $(BUILD_DIR)/aarch64/busy.log
A64_BUSY_DISK   = $(BUILD_DIR)/aarch64/busy.disk
#
# Then a program that says nothing itself, started in the background.
# That it is over is said by the kernel, while the shell's prompt sits
# there unfinished - a line the kernel's message waits behind, and must
# not wait behind for ever (console.rs: lines are kept whole, for a few
# ticks).
A64_BUSY_KEYS   = f o r e v e r spc shift-7 ret e c h o spc s t i l l spc h e r e ret \
                  c p r i m e s spc 1 0 0 spc shift-dot spc o u t spc shift-7 ret see:exited
# kernel-aarch64 too: the image it boots carries the user programs (the
# shell among them), and without it, run on its own, this booted the last
# image built - an old shell (journal entry 114).
aarch64-keys-test: CRASHED_DRIVER = serial
aarch64-keys-test: TERMINAL_KEYS =
aarch64-keys-test: EXPECT_TERMINAL =
aarch64-keys-test: EXPECT_SH1_DRAWN = $(SH1_DRAWN)
aarch64-keys-test: EXPECT_SIZE = ^24 80\s*$$
aarch64-keys-test: aarch64-test-disk kernel-aarch64
ifeq ($(HAVE_A64),yes)
	@echo "Booting the AArch64 kernel and typing at its serial port (log: $(A64_KEYS_LOG))..."
	@KEYS="$(TEST_KEYS)" SLOTS=4 QEMU_ARGS="-smp 4 -drive file=$(A64_TEST_DISK),if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
	    $(KERNEL64_DIR)/scripts/aarch64-boot.sh $(KERNEL_A64_IMAGE) $(A64_KEYS_LOG) 40
	@ARCH=aarch64 DISK=$(A64_TEST_DISK) TFSTOOL=$(TFSTOOL_RS) CWORDS_HOST=$(CWORDS_HOST) CWORDS_TAAJ=$(C_A64_BIN)/cwords CPRIMES_HOST=$(CPRIMES_HOST) CPRIMES_LIMIT=$(CPRIMES_LIMIT) TYPED="$(TEST_TYPED)" EXPECT="$(TEST_EXPECT)" \
	    $(KERNEL64_DIR)/scripts/check-boot.sh $(A64_KEYS_LOG) "" > $(A64_KEYS_LOG).out || { grep -a "^FAIL" $(A64_KEYS_LOG).out; echo "FAIL: the typed session on AArch64 (all of it in $(A64_KEYS_LOG).out)"; exit 1; }
	@echo "Booting it again, to type while a program computes without end (log: $(A64_BUSY_LOG))..."
	@cp $(A64_TEST_DISK) $(A64_BUSY_DISK)
	@KEYS="$(A64_BUSY_KEYS)" QEMU_ARGS="-drive file=$(A64_BUSY_DISK),if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
	    $(KERNEL64_DIR)/scripts/aarch64-boot.sh $(KERNEL_A64_IMAGE) $(A64_BUSY_LOG) 40
	@grep -aq '\[shell\] ran "echo still here"' $(A64_BUSY_LOG) && grep -aq '^still here' $(A64_BUSY_LOG) \
	    || { echo "FAIL: with a program computing in the background, the terminal showed nothing more (log: $(A64_BUSY_LOG))"; exit 1; }
	@grep -aq '"cprimes" exited with code 0' $(A64_BUSY_LOG) \
	    || { echo "FAIL: what the kernel said behind an unfinished line of the terminal never came out (log: $(A64_BUSY_LOG))"; exit 1; }
	@echo "aarch64-keys-test passed"

# The AArch64 kernel on a machine with UEFI firmware: TheTaaJBoot's
# loader for it (bootloader/src/boot/uefi/aarch64.c), on a FAT
# partition with the kernel's image beside it - what a memory stick for
# such a machine would hold.
#
# The firmware is QEMU's, from the qemu-efi-aarch64 package.
UEFI_A64_EFI  = $(BOOTLOADER_BUILD_DIR)/uefi/BOOTAA64.EFI
A64_ESP_IMG   = $(BUILD_DIR)/aarch64/esp.img
AAVMF_DIR     = /usr/share/AAVMF
HAVE_A64_UEFI := $(shell [ "$(HAVE_A64)" = yes ] && [ "$(HAVE_CLANG)" = yes ] && [ -f $(AAVMF_DIR)/AAVMF_CODE.fd ] && echo yes)

aarch64-esp: kernel-aarch64 kernel-key
ifeq ($(HAVE_A64_UEFI),yes)
	@echo "Building the UEFI loader for AArch64, and a partition with it and the kernel..."
	$(MAKE) -C $(UEFI_DIR) ROOT_DIR=$(abspath bootloader) MONOCYPHER=$(abspath $(MONOCYPHER_DIR)) KEY_HEADER_DIR=$(abspath $(KERNEL_KEY_DIR)) aarch64
	$(KERNEL_SIGN) sign $(KERNEL_KEY) $(KERNEL_A64_IMAGE)
	@rm -f $(A64_ESP_IMG)
	@# 32 MiB: the kernel is 8.4 MB, and crashrec-test puts a second one
	@# beside it - 16 no longer held two (m1-fixes-1). 48 MiB since
	@# stack-batch-2 (A64_ESP_KIB). (The installer's, the PC's, is 64 MiB
	@# since j102-kernel-1.)
	$(MKFS_FAT) -C -n $(ESP_LABEL) $(A64_ESP_IMG) $(A64_ESP_KIB) >/dev/null
	$(call esp-files,$(A64_ESP_IMG),$(A64_ESP_FILES))
else
	@echo "NOTE: no UEFI boot of AArch64 - it needs clang, lld and QEMU's firmware (sudo apt install clang lld qemu-efi-aarch64)"
endif

# As `make run-aarch64`, started by UEFI firmware. The firmware talks
# on the same serial port first; RUN_A64 adds QEMU options here too.
run-aarch64-uefi: aarch64-esp run-aarch64-disk
ifneq ($(HAVE_A64_UEFI),yes)
	@echo "ERROR: no UEFI boot of AArch64 - it needs clang, lld and QEMU's firmware (sudo apt install clang lld qemu-efi-aarch64)"; exit 1
endif
	@cp $(AAVMF_DIR)/AAVMF_VARS.fd $(BUILD_DIR)/aarch64/run-vars.fd
	@echo "(to leave QEMU: Ctrl+A, then X)"
	qemu-system-aarch64 -M virt,acpi=off -cpu cortex-a72 -smp 4 -m 512M -nographic \
	    -drive if=pflash,format=raw,readonly=on,file=$(AAVMF_DIR)/AAVMF_CODE.fd \
	    -drive if=pflash,format=raw,file=$(BUILD_DIR)/aarch64/run-vars.fd \
	    -drive file=$(A64_ESP_IMG),format=raw,if=none,id=esp -device virtio-blk-pci,drive=esp \
	    $(RUN_A64_DEVICES) $(RUN_A64)

aarch64-uefi-test: aarch64-esp aarch64-test-disk
ifeq ($(HAVE_A64_UEFI),yes)
	@$(KERNEL64_DIR)/scripts/aarch64-uefi-test.sh $(A64_ESP_IMG) $(A64_TEST_DISK) $(BUILD_DIR)/aarch64
else
	@echo "NOTE: aarch64-uefi-test skipped - it needs clang, lld and QEMU's firmware (sudo apt install clang lld qemu-efi-aarch64)"
endif

# The boot menu on AArch64 (K133): the loader's partition given a
# menu.cfg, booted three times as far as the kernel's device tree - the
# first entry after the timeout, "2" for one whose command line reaches
# the kernel as /chosen's bootargs, "3" for a kernel not there
# (scripts/aarch64-menu-test.sh).
aarch64-menu-test: aarch64-esp
ifeq ($(HAVE_A64_UEFI),yes)
	@$(KERNEL64_DIR)/scripts/aarch64-menu-test.sh $(A64_ESP_IMG) $(BUILD_DIR)/aarch64 $(AAVMF_DIR)
	@echo "aarch64-menu-test passed"
else
	@echo "NOTE: aarch64-menu-test skipped - it needs clang, lld and QEMU's firmware (sudo apt install clang lld qemu-efi-aarch64)"
endif

# The same on AArch64 (K107): AAVMF's Secure Boot firmware, with the same
# test key, and swtpm's TPM on virt's memory-mapped interface
# (scripts/secureboot-test.sh aarch64).
# The last boot's crash on AArch64 (K224): planted by the loader, handed
# over in /chosen's taaj,crash-record, deleted; written by the kernel
# itself through SetVariable (/chosen's taaj,efi-runtime, crash-rec-2) at
# boot (crashrec=write) and as a fault-null kernel stops
# (scripts/crashrec-test.sh).
aarch64-crashrec-test: aarch64-esp $(KERNEL_SIGN)
ifeq ($(HAVE_A64_UEFI),yes)
	@OBJCOPY=$(LLVM_OBJCOPY) KERNEL_SIGN=$(KERNEL_SIGN) KERNEL_KEY=$(KERNEL_KEY) $(KERNEL64_DIR)/scripts/crashrec-test.sh aarch64 $(A64_ESP_IMG) $(BUILD_DIR)
	@echo "aarch64-crashrec-test passed"
else
	@echo "NOTE: aarch64-crashrec-test skipped - it needs clang, lld and QEMU's firmware (sudo apt install clang lld qemu-efi-aarch64)"
endif

aarch64-secureboot-test: aarch64-esp
ifeq ($(HAVE_A64_UEFI),yes)
	@$(KERNEL64_DIR)/scripts/secureboot-test.sh aarch64 $(A64_ESP_IMG) $(BUILD_DIR) $(KERNEL_KEY).pub
	@echo "aarch64-secureboot-test passed"
else
	@echo "NOTE: aarch64-secureboot-test skipped - it needs clang, lld and QEMU's firmware (sudo apt install clang lld qemu-efi-aarch64)"
endif
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The network card, on both machines: each boots with its card wired to
# a program on this host that answers what `niccheck` sends
# (kernel64/scripts/net-test.sh, wire.py), and once more with the cable
# going nowhere. A disk of its own each: the other tests write to theirs.
NET64_LOG     = $(BUILD_DIR)/net64.log
NET_A64_LOG   = $(BUILD_DIR)/aarch64/net.log
net64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(NET64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/net-test.sh x86_64 $(ISO64_IMG) $(NET64_LOG).disk $(NET64_LOG)
	@echo "net64-test passed"

# USB: an xHCI controller, a keyboard typed on and a mouse clicked
# through QEMU's monitor, a key held, a keyboard plugged in and out;
# under BIOS, UEFI, and with the controller polled.
USB64_LOG = $(BUILD_DIR)/usb-64
usb64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(USB64_LOG).disk)
	@OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/usb-test.sh $(ISO64_IMG) $(USB64_LOG).disk $(USB64_LOG)
	@echo "usb64-test passed"

# USB 2.0 (K76): QEMU's usb-ehci with a keyboard and a stick - typed on,
# the stick served, then the system's disk itself - and ICH9's EHCI
# handing a full-speed keyboard to its UHCI companion (tools/ehci-test.sh).
EHCI64_LOG = $(BUILD_DIR)/ehci64.log
.PHONY: ehci64-test
ehci64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(EHCI64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) tools/ehci-test.sh $(ISO64_IMG) $(EHCI64_LOG).disk $(EHCI64_LOG)
	@echo "ehci64-test passed"

# The network through a USB adapter that comes and goes (net-usb-1):
# QEMU's usb-net as the only card - net started for the USB bus alone -
# DHCP and a TCP connection through it, then pulled out and another
# adapter put in (QEMU's monitor), and used (kernel64/scripts/
# net-usb-test.sh).
NET_USB64_LOG = $(BUILD_DIR)/net-usb64.log
net-usb64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(NET_USB64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/net-usb-test.sh $(ISO64_IMG) $(NET_USB64_LOG).disk $(NET_USB64_LOG)
	@echo "net-usb64-test passed"

# Wi-Fi end to end without a radio (K218, k218-sim-1): the kernel's
# `wifisim` word starts wlan with its simulated card and access point;
# a scan, a wrong passphrase refused, the right one joined, DHCP and
# pings through CCMP, leaving - and no passphrase in any log
# (kernel64/scripts/wifi-test.sh). Normal boots never start wlan.
WIFI64_LOG = $(BUILD_DIR)/wifi64.log
.PHONY: wifi64-test
wifi64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(WIFI64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/wifi-test.sh $(ISO64_DIR) $(WIFI64_LOG).disk $(WIFI64_LOG)
	@echo "wifi64-test passed"

# The Settings app's Network page (settings-net-1), from the keyboard,
# on a wired card and the simulated Wi-Fi radio (`wifisim`): the
# interfaces as netinfo shows them; an address set by hand on trial, put
# back by the network service when not kept, then kept; a scan, a join
# with the passphrase typed in the page, kept and forgotten; the
# firewall's rules; netinfo refused a change (only "net"), route's
# `address 0 dhcp` (kernel64/scripts/settings-net-test.sh).
SETTINGSNET64_LOG = $(BUILD_DIR)/settingsnet64.log
.PHONY: settingsnet64-test
settingsnet64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SETTINGSNET64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/settings-net-test.sh $(ISO64_DIR) $(SETTINGSNET64_LOG).disk $(SETTINGSNET64_LOG)
	@echo "settingsnet64-test passed"

# Interfaces kept across a boot (net-keep-1, docs/design/net-keep.md):
# `route ... --keep` writes /etc/network; five boots on one disk - kept
# by hand, back after the network service's restart and after a boot
# (pinged, a name resolved, DHCP never asked), the file damaged (DHCP's),
# back to DHCP kept, and a USB adapter set from a line the host wrote
# (kernel64/scripts/netkeep-test.sh, its network netkeep-wire.py).
NETKEEP64_LOG = $(BUILD_DIR)/netkeep64.log
.PHONY: netkeep64-test
netkeep64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(NETKEEP64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/netkeep-test.sh $(ISO64_DIR) $(NETKEEP64_LOG).disk $(NETKEEP64_LOG)
	@echo "netkeep64-test passed"

# Bluetooth LE keyboards end to end without a radio (bt-sim-1): the
# kernel's `btsim` word starts btsim, a simulated radio with two LE
# keyboards, in usbbt's place. `bt pair` with the passkey the keyboard
# shows, its keys typed into the shell; the keyboard away and back,
# reconnected with its bond; a Just Works keyboard bonded but closed,
# nothing it types taken; `bt bonds`; the bond kept sealed once the ring
# is unlocked, and read back by a restarted btd (bt-keyring-1)
# (kernel64/scripts/bt-sim-test.sh).
# Normal boots never start btsim.
BT_SIM64_LOG = $(BUILD_DIR)/bt-sim64.log
.PHONY: bt-sim64-test
bt-sim64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(BT_SIM64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/bt-sim-test.sh $(ISO64_DIR) $(BT_SIM64_LOG).disk $(BT_SIM64_LOG)
	@echo "bt-sim64-test passed"

# More PCI functions than a channel holds (32): VMware's 32 root ports
# filled the kernel's hand-off to init, and its disk was dropped. A q35
# with 40 root ports: every function reaches init, at boot and when
# keeper starts init again (scripts/manydev-test.sh).
MANYDEV64_LOG = $(BUILD_DIR)/manydev64.log
# Declared here, not on the .PHONY list at the top: a name added there
# beside another branch's is a conflict at every merge (2026-12-04:
# sched-6's vector64-test, at the same place).
.PHONY: manydev64-test
manydev64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(MANYDEV64_LOG).disk)
	@OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/manydev-test.sh $(ISO64_IMG) $(MANYDEV64_LOG).disk $(MANYDEV64_LOG)
	@echo "manydev64-test passed"

# init hung, not ended (E3, init-hang-1): keeper stops it and starts the
# next, which adopts every service (scripts/init-hang-test.sh).
INITHANG64_LOG = $(BUILD_DIR)/inithang64.log
.PHONY: inithang64-test
inithang64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(INITHANG64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/init-hang-test.sh $(ISO64_IMG) $(INITHANG64_LOG).disk $(INITHANG64_LOG)
	@echo "inithang64-test passed"

# The card's test with Intel's cards, driven by `e1000`: the 82540EM
# (QEMU's `e1000`, no MSI - polled) and the 82574L (`e1000e`, MSI-X:
# receive, transmit and the link on entries of their own, K79); then
# the network's tests over them - IP over the first, TCP the second.
# Booting from a USB stick (BIOS and UEFI) made of the test disk, and
# the loader reading a SATA CD.
STICK64_LOG = $(BUILD_DIR)/stick-64
stick64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(STICK64_LOG).disk)
	$(call hybrid64,$(STICK64_LOG).img,--append 3 0x7f $(STICK64_LOG).disk)
	@OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/stick-test.sh $(ISO64_IMG) $(STICK64_LOG).img $(STICK64_LOG).disk $(STICK64_LOG)
	@echo "stick64-test passed"

# K1, K12: started from a stick beside two disks, installed on the second,
# and every later start on the disk it was started from.
STICKINSTALL64_LOG = $(BUILD_DIR)/stickinstall-64
stickinstall64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the installed disk boots with the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(STICKINSTALL64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS))
	$(call put-boot,$(STICKINSTALL64_LOG).disk)
	$(call hybrid64,$(STICKINSTALL64_LOG).img,--append 3 0x7f $(STICKINSTALL64_LOG).disk)
	@OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/stick-install-test.sh $(STICKINSTALL64_LOG).img $(STICKINSTALL64_LOG)
	@echo "stickinstall64-test passed"

# The same with both disks on one SATA controller (K9, sata-disks-1): the
# system's is the one started from, not the one on the first port.
SATAINSTALL64_LOG = $(BUILD_DIR)/satainstall-64
.PHONY: satainstall64-test
satainstall64-test: iso64 cprogs64 tfstool-rs
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the installed disk boots with the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	$(call make-test-disk,$(SATAINSTALL64_LOG).disk,$(BOOT_PUT_DISK_BLOCKS))
	$(call put-boot,$(SATAINSTALL64_LOG).disk)
	$(call hybrid64,$(SATAINSTALL64_LOG).img,--append 3 0x7f $(SATAINSTALL64_LOG).disk)
	@OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/stick-install-test.sh $(SATAINSTALL64_LOG).img $(SATAINSTALL64_LOG) sata
	@echo "satainstall64-test passed"

# K76: two USB controllers, each with a driver of its own, their sticks
# and keyboards told apart; ten devices on one.
USBTWO64_LOG = $(BUILD_DIR)/usbtwo-64
.PHONY: usbtwo64-test
usbtwo64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(USBTWO64_LOG).disk)
	$(call hybrid64,$(USBTWO64_LOG).stick,--append 3 0x7f $(USBTWO64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/usb-two-test.sh $(ISO64_IMG) $(USBTWO64_LOG).disk $(USBTWO64_LOG).stick $(USBTWO64_LOG)
	@echo "usbtwo64-test passed"

# K76 step 2: four xHCI controllers, a place and a usb each - a mouse, a
# stick and a keyboard past the first two - and an EHCI controller no
# row drives, left alone.
USBMANY64_LOG = $(BUILD_DIR)/usbmany-64
.PHONY: usbmany64-test
usbmany64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(USBMANY64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/usb-many-test.sh $(ISO64_IMG) $(USBMANY64_LOG).disk $(USBMANY64_LOG)
	@echo "usbmany64-test passed"

# K11: the file service finds its volume in a GPT partition, on both
# CPUs - each one's test disk wrapped in a GUID partition table by
# `tfstool gpt`, as a PC's own disk is laid out.
GPT64_LOG = $(BUILD_DIR)/gpt64.log
gpt64-test: iso64 cprogs64 tfstool-rs aarch64-test-disk kernel-aarch64
	$(call make-test-disk,$(GPT64_LOG).volume)
	@$(TFSTOOL_RS) gpt $(GPT64_LOG).disk $(GPT64_LOG).volume
	@$(KERNEL64_DIR)/scripts/gpt-test.sh x86_64 $(ISO64_IMG) $(GPT64_LOG).disk $(GPT64_LOG)
ifeq ($(HAVE_A64),yes)
	@$(TFSTOOL_RS) gpt $(GPT64_LOG).aarch64.disk $(A64_TEST_DISK)
	@$(KERNEL64_DIR)/scripts/gpt-test.sh aarch64 $(KERNEL_A64_IMAGE) $(GPT64_LOG).aarch64.disk $(GPT64_LOG).aarch64
endif
	@echo "gpt64-test passed"

# Four boots, one part each (journal entry 159): one after another they
# were the longest part of make test64 (377 s). The test disk is made
# once; each boot has a copy of its own, as two QEMUs may not share one.
E1000_64_LOG = $(BUILD_DIR)/e1000-64
E1000_64_PARTS = e1000-64-82540em-test e1000-64-82574l-test e1000-64-ip-test e1000-64-tcp-test e1000-64-ipv6-test
.PHONY: e1000-64-disk $(E1000_64_PARTS)
e1000-64-disk: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(E1000_64_LOG).disk)

e1000-64-82540em-test: e1000-64-disk
	@cp $(E1000_64_LOG).disk $(E1000_64_LOG).82540em.disk
	@NIC=e1000 $(KERNEL64_DIR)/scripts/net-test.sh x86_64 $(ISO64_IMG) $(E1000_64_LOG).82540em.disk $(E1000_64_LOG).82540em
	@echo "$@ passed"

e1000-64-82574l-test: e1000-64-disk
	@cp $(E1000_64_LOG).disk $(E1000_64_LOG).82574l.disk
	@NIC=e1000e $(KERNEL64_DIR)/scripts/net-test.sh x86_64 $(ISO64_IMG) $(E1000_64_LOG).82574l.disk $(E1000_64_LOG).82574l
	@echo "$@ passed"

e1000-64-ip-test: e1000-64-disk
	@cp $(E1000_64_LOG).disk $(E1000_64_LOG).ip.disk
	@NIC=e1000 $(KERNEL64_DIR)/scripts/ip-test.sh x86_64 $(ISO64_IMG) $(E1000_64_LOG).ip.disk $(E1000_64_LOG).ip
	@echo "$@ passed"

e1000-64-tcp-test: e1000-64-disk
	@cp $(E1000_64_LOG).disk $(E1000_64_LOG).tcp.disk
	@NIC=e1000e $(KERNEL64_DIR)/scripts/tcp-test.sh x86_64 $(ISO64_IMG) $(E1000_64_LOG).tcp.disk $(E1000_64_LOG).tcp
	@echo "$@ passed"

# IPv6 through the 82540EM (K36): its filter told the groups IPv6
# speaks to, or no router is heard and nobody's questions answered.
e1000-64-ipv6-test: e1000-64-disk
	@cp $(E1000_64_LOG).disk $(E1000_64_LOG).ipv6.disk
	@NIC=e1000 $(KERNEL64_DIR)/scripts/ipv6-test.sh x86_64 $(ISO64_IMG) $(E1000_64_LOG).ipv6.disk $(E1000_64_LOG).ipv6
	@echo "$@ passed"

e1000-64-test: $(E1000_64_PARTS)
	@echo "e1000-64-test passed"

# Intel's 82576 (igb-1, K308), QEMU's `-device igb`, driven by `igb`:
# each boot a part, as e1000's. The card test (niccheck, the stall
# restart, the cable pulled out and put back, D3hot and back), TCP
# through it, IPv6 (its multicast filter told the groups ND speaks
# to), and the card behind VT-d with interrupt remapping.
IGB_64_LOG = $(BUILD_DIR)/igb-64
IGB_64_PARTS = igb-64-net-test igb-64-tcp-test igb-64-ipv6-test igb-64-iommu-test
.PHONY: igb-64-disk $(IGB_64_PARTS) igb-64-test
igb-64-disk: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(IGB_64_LOG).disk)

igb-64-net-test: igb-64-disk
	@cp $(IGB_64_LOG).disk $(IGB_64_LOG).net.disk
	@NIC=igb $(KERNEL64_DIR)/scripts/net-test.sh x86_64 $(ISO64_IMG) $(IGB_64_LOG).net.disk $(IGB_64_LOG).net
	@rm -f $(IGB_64_LOG).net.disk
	@echo "$@ passed"

igb-64-tcp-test: igb-64-disk
	@cp $(IGB_64_LOG).disk $(IGB_64_LOG).tcp.disk
	@NIC=igb $(KERNEL64_DIR)/scripts/tcp-test.sh x86_64 $(ISO64_IMG) $(IGB_64_LOG).tcp.disk $(IGB_64_LOG).tcp
	@rm -f $(IGB_64_LOG).tcp.disk
	@echo "$@ passed"

igb-64-ipv6-test: igb-64-disk
	@cp $(IGB_64_LOG).disk $(IGB_64_LOG).ipv6.disk
	@NIC=igb $(KERNEL64_DIR)/scripts/ipv6-test.sh x86_64 $(ISO64_IMG) $(IGB_64_LOG).ipv6.disk $(IGB_64_LOG).ipv6
	@rm -f $(IGB_64_LOG).ipv6.disk
	@echo "$@ passed"

# The q35 of iommu64-test (VT-d, interrupt remapping, the disk on NVMe),
# its card the 82576 alone.
igb-64-iommu-test: igb-64-disk
ifneq ($(HAVE_CLANG),yes)
	@echo "FAIL: the q35 boot needs the UEFI loader, which needs clang and lld (sudo apt install clang lld)"; exit 1
endif
	@cp $(IGB_64_LOG).disk $(IGB_64_LOG).iommu.disk
	@NET_CARD=igb OVMF=$(OVMF) $(KERNEL64_DIR)/scripts/iommu-test.sh $(ISO64_IMG) $(IGB_64_LOG).iommu.disk $(IGB_64_LOG).iommu
	@rm -f $(IGB_64_LOG).iommu.disk $(IGB_64_LOG).iommu.disk.iommu
	@echo "$@ passed"

igb-64-test: $(IGB_64_PARTS)
	@echo "igb-64-test passed"

# Runtime power management (K83, big-pm-1): the 82574L put in D3hot when
# no frame went in or out for 3 s, woken by the next frame to send, the
# traffic whole (tools/idle-test.sh). On a copy of the tests' ISO whose
# menu gives the kernel `e1000.idle=3` (init passes `e1000.` words on as
# the driver's options), as nettap-iso64's.
# K246: and `e1000.itr=IDLE_ITR` (4000 interrupts a second at most, past
# QEMU's own floor of about 7800 (an interval of 500); `off`
# to compare: the test then requires no throttling and says how many
# interrupts the transfer took, from QEMU's trace).
IDLE64_LOG = $(BUILD_DIR)/idle64.log
IDLE64_DIR = $(BUILD_DIR)/idle64
IDLE_ITR ?= 4000
.PHONY: idle-iso64 idle64-test
idle-iso64: iso64
	@# (Made every time: IDLE_ITR may differ from the last.)
	@rm -rf $(IDLE64_DIR) && mkdir -p $(IDLE64_DIR) && cp -r $(ISO64_DIR) $(IDLE64_DIR)/iso
	@printf '%s\n' '# idle64-test (K83): every self-test, and e1000.idle' \
	    'timeout 0' 'entry TheTaaJ | default | e1000.idle=3 e1000.itr=$(IDLE_ITR)' > $(IDLE64_DIR)/iso/kernel/menu.cfg
	@TZ=UTC0 mcopy -o -i $(IDLE64_DIR)/iso/efiboot.img $(IDLE64_DIR)/iso/kernel/menu.cfg ::/kernel/menu.cfg
	@$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img --append 2 0xef $(IDLE64_DIR)/iso/efiboot.img -o $(IDLE64_DIR)/idle.iso $(IDLE64_DIR)/iso > /dev/null
	@rm -rf $(IDLE64_DIR)/iso
idle64-test: idle-iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(IDLE64_LOG).disk)
	@ITR=$(IDLE_ITR) sh tools/idle-test.sh $(IDLE64_DIR)/idle.iso $(IDLE64_LOG).disk $(IDLE64_LOG) $(KERNEL64_DIR)/scripts
	@echo "idle64-test passed"

aarch64-net-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(NET_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/net-test.sh aarch64 $(KERNEL_A64_IMAGE) $(NET_A64_LOG).disk $(NET_A64_LOG)
	@echo "aarch64-net-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The kernel's log over the network on AArch64 (K225, netdebug-aarch64-1):
# netdebug64-test's first boot on QEMU virt - the e1000 on its PCI bus
# kept by the kernel, its log to the host as UDP - and a second boot whose
# bridge is not dma-coherent, where the kernel must leave the card alone
# (scripts/aarch64-netdebug-test.sh). Then (k225-netdebug-1, k225-rest-1)
# a virtio card on PCI, a virtio-mmio card of each interface, and gdb over
# the e1000: the kernel built with gdb-stub, in a target directory of its
# own (target/gdb-stub, as netdebug64-test's), driven by
# scripts/gdb-client.py.
NETDEBUG_A64_LOG = $(BUILD_DIR)/aarch64/netdebug.log
NETDEBUG_A64_GDB = $(KERNEL64_DIR)/target/gdb-stub
# With UEFI's tools (k225-rest-2's third review), a seventh boot through
# AAVMF and TheTaaJBoot: the loader's partition, and the key to sign the
# gdb-stub kernel with.
aarch64-netdebug-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs $(if $(filter yes,$(HAVE_A64_UEFI)),aarch64-esp $(KERNEL_SIGN))
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(NETDEBUG_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	cd $(KERNEL64_DIR) && cargo build --release --quiet --features gdb-stub --target $(KERNEL_A64_TARGET) --target-dir target/gdb-stub
	@python3 $(KERNEL64_DIR)/scripts/fill-symbols.py $(NETDEBUG_A64_GDB)/$(KERNEL_A64_TARGET)/release/kernel64 > /dev/null
	$(LLVM_OBJCOPY) $(KERNEL_A64_IMAGE_FLAGS) $(NETDEBUG_A64_GDB)/$(KERNEL_A64_TARGET)/release/kernel64 $(BUILD_DIR)/aarch64/Image-gdb
	@GDB_IMAGE=$(BUILD_DIR)/aarch64/Image-gdb GDB_ELF=$(NETDEBUG_A64_GDB)/$(KERNEL_A64_TARGET)/release/kernel64 \
	    $(if $(filter yes,$(HAVE_A64_UEFI)),ESP=$(A64_ESP_IMG) KERNEL_SIGN=$(KERNEL_SIGN) KERNEL_KEY=$(KERNEL_KEY)) \
	    $(KERNEL64_DIR)/scripts/aarch64-netdebug-test.sh $(KERNEL_A64_IMAGE) $(NETDEBUG_A64_LOG).disk $(NETDEBUG_A64_LOG)
	@rm -f $(NETDEBUG_A64_LOG).disk
	@echo "aarch64-netdebug-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# PCI Express on AArch64 (K167): the system's disk on AHCI, NVMe and a
# USB stick on xHCI, each on QEMU virt's PCI bus, the kernel placing the
# BARs and the interrupts messages through the v2m frame
# (scripts/aarch64-pci-test.sh); and an Intel card on it, e1000e (MSI),
# through the network test.
PCI_A64_LOG = $(BUILD_DIR)/aarch64/pci.log
aarch64-pci-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(PCI_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/aarch64-pci-test.sh $(KERNEL_A64_IMAGE) $(PCI_A64_LOG).disk $(PCI_A64_LOG)
	@echo "aarch64-pci-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The same three on a GICv3 machine (K207): no v2m frame, but an ITS -
# every driver's messages become LPIs, told apart by requester ID.
PCI_ITS_A64_LOG = $(BUILD_DIR)/aarch64/pci-its.log
aarch64-its-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(PCI_ITS_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@GIC=3 TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/aarch64-pci-test.sh $(KERNEL_A64_IMAGE) $(PCI_ITS_A64_LOG).disk $(PCI_ITS_A64_LOG)
	@echo "aarch64-its-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# K79's move test on AArch64 (small-kernel-1, scripts/aarch64-cpuoff-test.sh):
# NVMe on four CPUs and virtio-net, `cpuoff=cycle` - CPU 1 switched off
# and on three times under load, its message interrupts moved off it and home again:
# rerouted in the distributor (GICv2's v2m) and moved between the ITS's
# collections (GICv3, MOVI).
CPUOFF_A64_LOG = $(BUILD_DIR)/aarch64/cpuoff.log
.PHONY: aarch64-cpuoff-test
aarch64-cpuoff-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(CPUOFF_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/aarch64-cpuoff-test.sh $(KERNEL_A64_IMAGE) $(CPUOFF_A64_LOG).disk $(CPUOFF_A64_LOG)
	@echo "aarch64-cpuoff-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The same four through ARM's IOMMU (K221): QEMU virt's SMMUv3 in front
# of the PCI bus - each controller's DMA, and its messages, through it;
# the disk drivers giving their controllers the clients' memory (K80);
# and QEMU's edu device on the AHCI machine, whose write after its
# mapping closed must be refused.
PCI_SMMU_A64_LOG = $(BUILD_DIR)/aarch64/pci-smmu.log
aarch64-smmu-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(PCI_SMMU_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@SMMU=1 TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/aarch64-pci-test.sh $(KERNEL_A64_IMAGE) $(PCI_SMMU_A64_LOG).disk $(PCI_SMMU_A64_LOG)
	@echo "aarch64-smmu-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The same three, and the e1000e card, on a bridge whose devices do not
# see the CPUs' caches (K206): the tree without its "dma-coherent"; the
# kernel maps each driver's DMA memory uncached.
PCI_NC_A64_LOG = $(BUILD_DIR)/aarch64/pci-noncoherent.log
E1000_NC_A64_LOG = $(BUILD_DIR)/aarch64/e1000-noncoherent.log
aarch64-noncoherent-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(PCI_NC_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@NONCOHERENT=1 TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/aarch64-pci-test.sh $(KERNEL_A64_IMAGE) $(PCI_NC_A64_LOG).disk $(PCI_NC_A64_LOG)
	$(call make-test-disk-from,$(E1000_NC_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@NONCOHERENT=1 NIC=e1000e $(KERNEL64_DIR)/scripts/net-test.sh aarch64 $(KERNEL_A64_IMAGE) $(E1000_NC_A64_LOG).disk $(E1000_NC_A64_LOG)
	@echo "aarch64-noncoherent-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

SWAP_A64_LOG = $(BUILD_DIR)/aarch64/swap.log
# Rust's std on TheTaaJ (J15): the pinned nightly with std and the libc
# crate patched for target_os = "taaj" (tools/build-std.sh, ports/rust),
# and a program built with it - rusthello, ports/rust/hello - run on both
# CPUs (scripts/std-test.sh). Each toolchain's programs are built in a
# directory of its own stamp: -Zbuild-std does not see std change.
RUST_TAAJ     = host-tools/rust-taaj
RUST_STD_DIR  = $(BUILD_DIR)/rust-taaj
STD64_LOG     = $(BUILD_DIR)/std64.log
STD_A64_LOG   = $(BUILD_DIR)/aarch64/std.log
.PHONY: rust-std rusthello64 rusthello-aarch64 std64-test aarch64-std-test
rust-std:
	@sh tools/build-std.sh

# rust-std-libs ARCH LIBC_DIR CXX_DIR: the libraries a std program for
# ARCH links with, in RUST_STD_DIR/ARCH (below; rust-hello's, and the disk
# tools' since selfbuild-5).
define rust-std-libs
	@mkdir -p $(RUST_STD_DIR)/$(1)
	@ln -sf $(abspath $(2))/libc.a $(RUST_STD_DIR)/$(1)/libc.a
	@for l in m rt pthread; do [ -f $(RUST_STD_DIR)/$(1)/lib$$l.a ] || $(LLVM_AR) rc $(RUST_STD_DIR)/$(1)/lib$$l.a; done
	@rm -f $(RUST_STD_DIR)/$(1)/libunwind.a && $(LLVM_AR) rcs $(RUST_STD_DIR)/$(1)/libunwind.a $(3)/obj/unwind/*.o
endef
# rust-hello ARCH LIBC_DIR CXX_DIR: rusthello for ARCH, linked as a C++
# program is (user/cxx.ld, which keeps the unwind tables), with LIBC_DIR's
# libc.a (its -lm, -lrt and -lpthread empty: all of it is in libc.a) and
# the C++ port's libunwind, from CXX_DIR (the unwinder std's backtraces
# and panics use - one, the same as C++ programs': a stand-in in libc
# clashed with it).
define rust-hello
	$(call rust-std-libs,$(1),$(2),$(3))
	@# cargo does not see libc.a change (it is only -L'd): a libc.a newer than
	@# the program, and cargo's copy of the program goes, so it is linked
	@# again - never left linked with an older C library (hardfloat-1).
	@[ $(RUST_STD_DIR)/rusthello-$(1) -nt $(2)/libc.a ] || rm -f $(RUST_STD_DIR)/target/$$(cut -c1-16 $(RUST_TAAJ)/.taaj-stamp)/$(1)-unknown-taaj/release/rusthello
	cd ports/rust/hello && RUSTC=$(abspath $(RUST_TAAJ))/bin/rustc \
	    RUSTFLAGS="-L $(abspath $(RUST_STD_DIR))/$(1) -C link-arg=-T$(abspath user/cxx.ld) -C link-arg=-lunwind" \
	    $(abspath $(RUST_TAAJ))/bin/cargo build --release -q --offline -Zbuild-std=std,panic_unwind -Zjson-target-spec \
	    --target ../$(1)-unknown-taaj.json --target-dir $(abspath $(RUST_STD_DIR))/target/$$(cut -c1-16 $(abspath $(RUST_TAAJ))/.taaj-stamp)
	@cp $(RUST_STD_DIR)/target/$$(cut -c1-16 $(RUST_TAAJ)/.taaj-stamp)/$(1)-unknown-taaj/release/rusthello $(RUST_STD_DIR)/rusthello-$(1)
endef

rusthello64: rust-std libc64 cxx64
	$(call rust-hello,x86_64,$(C_BIN),$(CXX_X86_DIR))

rusthello-aarch64: rust-std cprogs-aarch64 cxx-aarch64
	$(call rust-hello,aarch64,$(C_A64_BIN),$(CXX_A64_DIR))

# Rust's std as a shared library (K216 step 7, k216-shared-7):
# libstd-HASH.so, built by tools/build-std-so.sh from the same patched
# sources (it says why HASH, and why not -Zbuild-std), and rusthello
# built -C prefer-dynamic against it - in RUST_STD_DIR/std-so/ARCH.
# A std program is linked with libc.so and libunwind.so (the C++
# port's, shared: one unwinder in a process) and, being a program,
# libc_nonshared.a (the dynamic target's post-link-objects); the
# library takes library_note.o. RUST_STD_DIR/ARCH-dyn holds them, as
# ARCH holds the static link's (rust-std-libs). Static std stays the
# default: nothing else changes.
# rust-std-so ARCH C_DIR CXX_DIR: the library and its sysroot.
define rust-std-so
	@mkdir -p $(RUST_STD_DIR)/$(1)-dyn
	@ln -sf $(abspath $(2))/libc.so $(abspath $(2))/libc_nonshared.a $(abspath $(2))/pic/library_note.o \
	    $(abspath $(3))/shared/libunwind.so $(RUST_STD_DIR)/$(1)-dyn/
	@# Named by std's libc crate (-lm, -lrt, ...): all of it is libc.so.
	@for l in m rt pthread util dl; do [ -f $(RUST_STD_DIR)/$(1)-dyn/lib$$l.a ] || $(LLVM_AR) rc $(RUST_STD_DIR)/$(1)-dyn/lib$$l.a; done
	@LLVM_NM=$(LLVM_NM) LLVM_OBJCOPY=$(LLVM_OBJCOPY) tools/build-std-so.sh $(1) $(RUST_STD_DIR)/std-so/$(1) $(RUST_STD_DIR)/$(1)-dyn
endef
# rust-hello-dyn ARCH: rusthello against it, in a directory of the
# library's own name (cargo does not see a sysroot change), as
# RUST_STD_DIR/rusthello-dyn-ARCH.
define rust-hello-dyn
	cd ports/rust/hello && RUSTC=$(abspath $(RUST_TAAJ))/bin/rustc \
	    RUSTFLAGS="--sysroot $(abspath $(RUST_STD_DIR))/std-so/$(1)/sysroot -L $(abspath $(RUST_STD_DIR))/$(1)-dyn -C prefer-dynamic -C link-arg=-lunwind -C link-arg=-s" \
	    $(abspath $(RUST_TAAJ))/bin/cargo build --release -q --offline -Zjson-target-spec \
	    --target ../dynamic/$(1)-unknown-taaj.json --target-dir $(abspath $(RUST_STD_DIR))/hello-dyn/$$(cat $(abspath $(RUST_STD_DIR))/std-so/$(1)/name)
	@cp $(RUST_STD_DIR)/hello-dyn/$$(cat $(RUST_STD_DIR)/std-so/$(1)/name)/$(1)-unknown-taaj/release/rusthello $(RUST_STD_DIR)/rusthello-dyn-$(1)
endef
# rust-std-package ARCH: the rust-std package, lib/libstd-HASH.so,
# needing libc and libunwind; RUST_STD_DIR/std-so/ARCH/rust-std-VERSION.pkg.
define rust-std-package
	@$(PKGTOOL) pack $(RUST_STD_DIR)/std-so/$(1)/rust-std-$(PACKAGE_VERSION).pkg --key $(SIGNING_KEY).seed --name rust-std \
	    --version $(PACKAGE_VERSION) --summary "Rust's standard library, shared, for programs built against this very build of it" \
	    --needs libc --needs libunwind --dir lib \
	    --file lib/$$(cat $(RUST_STD_DIR)/std-so/$(1)/name)=$(RUST_STD_DIR)/std-so/$(1)/$$(cat $(RUST_STD_DIR)/std-so/$(1)/name) > /dev/null
endef
RUST_STD_PKG_X86 = $(RUST_STD_DIR)/std-so/x86_64/rust-std-$(PACKAGE_VERSION).pkg
RUST_STD_PKG_A64 = $(RUST_STD_DIR)/std-so/aarch64/rust-std-$(PACKAGE_VERSION).pkg
.PHONY: rusthello-dyn64 rusthello-dyn-aarch64 rust-std-package64 rust-std-package-aarch64
rusthello-dyn64: rust-std libc-shared64 cxx-shared64 tfstool-rs
	$(call rust-std-so,x86_64,$(C_BIN),$(CXX_X86_DIR))
	$(call rust-hello-dyn,x86_64)
	$(call rust-std-package,x86_64)
rusthello-dyn-aarch64: rust-std libc-shared-aarch64 cxx-shared-aarch64 tfstool-rs
	$(call rust-std-so,aarch64,$(C_A64_BIN),$(CXX_A64_DIR))
	$(call rust-hello-dyn,aarch64)
	$(call rust-std-package,aarch64)
rust-std-package64: rusthello-dyn64
rust-std-package-aarch64: rusthello-dyn-aarch64

# Rust libraries loaded later into a Rust program with std inside
# (k261-macros-1): the shape of rustc and its proc-macros, with what can
# be built today (ports/rust/late/src/main.rs says how). rustlate: std
# static (-Zbuild-std), libc.so and libunwind.so shared (the dynamic
# target); liblatea.so and liblateb.so: dylibs built -C prefer-dynamic
# against libstd-HASH.so (its sysroot), lateb needing latea; the two in
# a package of their own, rust-late, needing rust-std. In
# RUST_STD_DIR/late-ARCH.
# rust-late ARCH
define rust-late
	@mkdir -p $(RUST_STD_DIR)/late-$(1)
	cd ports/rust/late && RUSTC=$(abspath $(RUST_TAAJ))/bin/rustc \
	    RUSTFLAGS="-L $(abspath $(RUST_STD_DIR))/$(1)-dyn -C link-arg=-lunwind -C link-arg=-s" \
	    $(abspath $(RUST_TAAJ))/bin/cargo build --release -q --offline -Zbuild-std=std,panic_unwind -Zjson-target-spec \
	    --target ../dynamic/$(1)-unknown-taaj.json --target-dir $(abspath $(RUST_STD_DIR))/late-target/$$(cut -c1-16 $(abspath $(RUST_TAAJ))/.taaj-stamp)
	@cp $(RUST_STD_DIR)/late-target/$$(cut -c1-16 $(RUST_TAAJ)/.taaj-stamp)/$(1)-unknown-taaj/release/rustlate $(RUST_STD_DIR)/late-$(1)/rustlate
	@for lib in latea lateb; do \
	    if [ $$lib = lateb ]; then more="-C link-arg=$(abspath $(RUST_STD_DIR))/late-$(1)/liblatea.so"; else more=""; fi; \
	    RUSTC_BOOTSTRAP=1 $(RUST_TAAJ)/bin/rustc --edition 2021 --crate-type dylib --crate-name $$lib -C prefer-dynamic -C opt-level=2 -C panic=unwind \
	        --sysroot $(RUST_STD_DIR)/std-so/$(1)/sysroot -L $(RUST_STD_DIR)/$(1)-dyn -C link-arg=-lunwind -C link-arg=-s $$more \
	        -Zunstable-options --target ports/rust/dynamic/$(1)-unknown-taaj.json \
	        ports/rust/late/$$lib.rs -o $(RUST_STD_DIR)/late-$(1)/lib$$lib.so || exit 1; \
	done
	@$(PKGTOOL) pack $(RUST_STD_DIR)/late-$(1)/rust-late-$(PACKAGE_VERSION).pkg --key $(SIGNING_KEY).seed --name rust-late \
	    --version $(PACKAGE_VERSION) --summary "k261-macros-1's Rust libraries loaded later (std64-test)" \
	    --needs rust-std --dir lib --file lib/liblatea.so=$(RUST_STD_DIR)/late-$(1)/liblatea.so \
	    --file lib/liblateb.so=$(RUST_STD_DIR)/late-$(1)/liblateb.so > /dev/null
endef
RUST_LATE_PKG_X86 = $(RUST_STD_DIR)/late-x86_64/rust-late-$(PACKAGE_VERSION).pkg
RUST_LATE_PKG_A64 = $(RUST_STD_DIR)/late-aarch64/rust-late-$(PACKAGE_VERSION).pkg
.PHONY: rustlate64 rustlate-aarch64
rustlate64: rusthello-dyn64
	$(call rust-late,x86_64)
rustlate-aarch64: rusthello-dyn-aarch64
	$(call rust-late,aarch64)

# The std test's disk has libc's, libunwind's and rust-std's packages in
# use, and rusthello built both ways: /bin/rusthello (static, from the
# shell) and /bin/drusthello (shared, started by sh, which asks imaged).
# x86_64's disk is 64 MiB (16384 blocks), not BOOT_TEST_DISK_BLOCKS: its
# 142 signed programs and the three packages no longer fit in 32 MiB
# (stack-night-2's full test: "put: no free blocks" for rusthello).
# AArch64's too since stack-batch-2: its programs grew past the room the
# three packages and rustlate need ("cannot put rustlate on the disk",
# its full test, 2026-12-30).
std64-test aarch64-std-test: TEST_LIBC_PACKAGE = yes
std64-test: iso64 cprogs64 tfstool-rs rusthello64 rusthello-dyn64 cxx-package64 rustlate64
	$(call make-test-disk,$(STD64_LOG).disk,16384)
	$(call put-store-package,$(STD64_LOG).disk,$(LIBUNWIND_PKG_X86),libunwind)
	$(call put-store-package,$(STD64_LOG).disk,$(RUST_STD_PKG_X86),rust-std)
	$(call put-store-package,$(STD64_LOG).disk,$(RUST_LATE_PKG_X86),rust-late)
	$(call sign-disk-for,$(STD64_LOG).disk,rusthello=$(RUST_STD_DIR)/rusthello-x86_64 drusthello=$(RUST_STD_DIR)/rusthello-dyn-x86_64 rustlate=$(RUST_STD_DIR)/late-x86_64/rustlate)
	@TFSTOOL=$(TFSTOOL_RS) DYN_PROGRAM=$(RUST_STD_DIR)/rusthello-dyn-x86_64 STD_SO=$$(cat $(RUST_STD_DIR)/std-so/x86_64/name) LATE_PROGRAM=$(RUST_STD_DIR)/late-x86_64/rustlate \
	    $(KERNEL64_DIR)/scripts/std-test.sh x86_64 $(ISO64_IMG) $(STD64_LOG).disk $(STD64_LOG) $(RUST_STD_DIR)/rusthello-x86_64
	@echo "std64-test passed"

aarch64-std-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs rusthello-aarch64 rusthello-dyn-aarch64 cxx-package-aarch64 rustlate-aarch64
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(STD_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),16384)
	$(call put-store-package,$(STD_A64_LOG).disk,$(LIBUNWIND_PKG_A64),libunwind)
	$(call put-store-package,$(STD_A64_LOG).disk,$(RUST_STD_PKG_A64),rust-std)
	$(call put-store-package,$(STD_A64_LOG).disk,$(RUST_LATE_PKG_A64),rust-late)
	$(call sign-disk-for,$(STD_A64_LOG).disk,rusthello=$(RUST_STD_DIR)/rusthello-aarch64 drusthello=$(RUST_STD_DIR)/rusthello-dyn-aarch64 rustlate=$(RUST_STD_DIR)/late-aarch64/rustlate)
	@TFSTOOL=$(TFSTOOL_RS) DYN_PROGRAM=$(RUST_STD_DIR)/rusthello-dyn-aarch64 STD_SO=$$(cat $(RUST_STD_DIR)/std-so/aarch64/name) LATE_PROGRAM=$(RUST_STD_DIR)/late-aarch64/rustlate \
	    $(KERNEL64_DIR)/scripts/std-test.sh aarch64 $(KERNEL_A64_IMAGE) $(STD_A64_LOG).disk $(STD_A64_LOG) $(RUST_STD_DIR)/rusthello-aarch64
	@echo "aarch64-std-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# (Below HAVE_A64's definition: above it, `ifeq` reads it empty and the
# part is skipped, saying so - as aarch64-stall-test first was.)
aarch64-stall-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(STALL_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),32768)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/stall-test.sh aarch64 $(KERNEL_A64_IMAGE) $(STALL_A64_LOG).disk $(STALL_A64_LOG)
	@echo "aarch64-stall-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

aarch64-keyring-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(KEYRING_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(BOOT_PUT_DISK_BLOCKS),pkg)
	@PKG=$(A64_USER_BIN)/pkg PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/keyring-test.sh aarch64 $(KERNEL_A64_IMAGE) $(KEYRING_A64_LOG).disk $(KEYRING_A64_LOG)
	@echo "aarch64-keyring-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

aarch64-swap-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SWAP_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(SWAP_TEST_DISK_BLOCKS))
	@$(KERNEL64_DIR)/scripts/swap-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SWAP_A64_LOG).disk $(SWAP_A64_LOG)
	@echo "aarch64-swap-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

JIT_A64_LOG = $(BUILD_DIR)/aarch64/jit.log
aarch64-jit-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(JIT_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/jit-test.sh aarch64 $(KERNEL_A64_IMAGE) $(JIT_A64_LOG).disk $(JIT_A64_LOG)
	@echo "aarch64-jit-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

HEAPSWAP_A64_LOG = $(BUILD_DIR)/aarch64/heapswap.log
aarch64-heapswap-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(HEAPSWAP_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(SWAP_TEST_DISK_BLOCKS))
	@$(KERNEL64_DIR)/scripts/heapswap-test.sh aarch64 $(KERNEL_A64_IMAGE) $(HEAPSWAP_A64_LOG).disk $(HEAPSWAP_A64_LOG)
	@echo "aarch64-heapswap-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

aarch64-paged-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(PAGED_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(PAGED_TEST_DISK_BLOCKS),$(PAGED_PROGRAMS))
	@$(KERNEL64_DIR)/scripts/paged-test.sh aarch64 $(KERNEL_A64_IMAGE) $(PAGED_A64_LOG).disk $(PAGED_A64_LOG)
	@echo "aarch64-paged-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

aarch64-swaplimit-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SWAPLIMIT_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(SWAP_TEST_DISK_BLOCKS))
	@$(KERNEL64_DIR)/scripts/swaplimit-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SWAPLIMIT_A64_LOG).disk $(SWAPLIMIT_A64_LOG)
	@echo "aarch64-swaplimit-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

aarch64-memmanager-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(MEMMANAGER_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/memory-manager-test.sh aarch64 $(KERNEL_A64_IMAGE) $(MEMMANAGER_A64_LOG).disk $(MEMMANAGER_A64_LOG)
	@echo "aarch64-memmanager-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# Two network cards, two networks, and the routing table (K57)
# (scripts/route-test.sh), on both CPUs.
ROUTE64_LOG = $(BUILD_DIR)/route64.log
route64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(ROUTE64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/route-test.sh x86_64 $(ISO64_IMG) $(ROUTE64_LOG).disk $(ROUTE64_LOG)
	@echo "route64-test passed"

# The device manager's table (K76, k76-devmgr-1): three virtio disks and
# two e1000s, each given a driver of its own by one row of
# devices/drivers.table; the second card's driver killed and started
# again on the same device (scripts/devmgr-test.sh).
DEVMGR64_LOG = $(BUILD_DIR)/devmgr64.log
devmgr64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(DEVMGR64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/devmgr-test.sh $(ISO64_IMG) $(DEVMGR64_LOG).disk $(DEVMGR64_LOG)
	@echo "devmgr64-test passed"

ROUTE_A64_LOG = $(BUILD_DIR)/aarch64/route.log
aarch64-route-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(ROUTE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/route-test.sh aarch64 $(KERNEL_A64_IMAGE) $(ROUTE_A64_LOG).disk $(ROUTE_A64_LOG)
	@echo "aarch64-route-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The interfaces and the routing table from a program (K209): netinfo
# shows them, route (net.admin) sets a route a ping then takes, and
# takes it away; netinfo, given only net, is refused
# (scripts/netinfo-test.sh).
NETINFO64_LOG = $(BUILD_DIR)/netinfo64.log
netinfo64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(NETINFO64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/netinfo-test.sh x86_64 $(ISO64_IMG) $(NETINFO64_LOG).disk $(NETINFO64_LOG)
	@echo "netinfo64-test passed"

NETINFO_A64_LOG = $(BUILD_DIR)/aarch64/netinfo.log
aarch64-netinfo-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(NETINFO_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/netinfo-test.sh aarch64 $(KERNEL_A64_IMAGE) $(NETINFO_A64_LOG).disk $(NETINFO_A64_LOG)
	@echo "aarch64-netinfo-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# TCP over a network that loses frames (K35): 10 in a hundred dropped
# by the network service, each way, and 1 MiB fetched over HTTP three
# times (scripts/lossy-test.sh).
LOSSY64_LOG = $(BUILD_DIR)/lossy64.log
lossy64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(LOSSY64_LOG).disk,$(HTTP_DISK_BLOCKS))
	$(call make-http-disk,$(LOSSY64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/lossy-test.sh x86_64 $(ISO64_IMG) $(LOSSY64_LOG).disk $(LOSSY64_LOG) $(LOSSY64_LOG).disk.big
	@echo "lossy64-test passed"

# The same on AArch64 (K168): its script takes the CPU.
LOSSY_A64_LOG = $(BUILD_DIR)/aarch64/lossy.log
aarch64-lossy-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(LOSSY_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(HTTP_DISK_BLOCKS))
	$(call make-http-disk,$(LOSSY_A64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/lossy-test.sh aarch64 $(KERNEL_A64_IMAGE) $(LOSSY_A64_LOG).disk $(LOSSY_A64_LOG) $(LOSSY_A64_LOG).disk.big
	@echo "aarch64-lossy-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# Sound on AArch64 (K127): virtio-snd in memory, driven by `vsound` -
# two tones from `beep`, measured in QEMU's recording
# (scripts/aarch64-sound-test.sh).
SOUND_A64_LOG = $(BUILD_DIR)/aarch64/sound.log
.PHONY: aarch64-sound-test
aarch64-sound-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SOUND_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/aarch64-sound-test.sh $(KERNEL_A64_IMAGE) $(SOUND_A64_LOG).disk $(SOUND_A64_LOG)
	@echo "aarch64-sound-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

E1000_A64_LOG = $(BUILD_DIR)/aarch64/e1000.log
aarch64-e1000-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(E1000_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@NIC=e1000e $(KERNEL64_DIR)/scripts/net-test.sh aarch64 $(KERNEL_A64_IMAGE) $(E1000_A64_LOG).disk $(E1000_A64_LOG)
	@echo "aarch64-e1000-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The 82576 on virt's PCI Express (igb-1): the same card test.
IGB_A64_LOG = $(BUILD_DIR)/aarch64/igb.log
aarch64-igb-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(IGB_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@NIC=igb $(KERNEL64_DIR)/scripts/net-test.sh aarch64 $(KERNEL_A64_IMAGE) $(IGB_A64_LOG).disk $(IGB_A64_LOG)
	@echo "aarch64-igb-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# poweroff and reboot on AArch64: PSCI, through the power handle
# (scripts/power-test.sh).
POWER_A64_LOG = $(BUILD_DIR)/aarch64/power.log
aarch64-power-test: kernel-aarch64
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@$(KERNEL64_DIR)/scripts/power-test.sh aarch64 $(KERNEL_A64_IMAGE) $(POWER_A64_LOG)
	@echo "aarch64-power-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# /mnt (J67, J68, kernel64/scripts/mnt-test.sh): FAT volumes made on
# this host with mkfs.fat and mtools, on a second disk - one FAT32
# throughout, one FAT16 partition - read and written by the machine's
# programs, then checked here by mtools and fsck.fat. Then exFAT (J119,
# tools/mnt-exfat-test.sh): a volume made by the fat crate's builder
# (exfatmake) on the whole disk, read and written there, then held to
# fsck.exfat and read back by fattool; and one in an MBR partition with
# its dirty flag set, which mnt must serve read only.
# Then ext4 (J119, tools/mnt-ext4-test.sh): a volume mkfs.ext4 makes, in
# a Linux partition, read - links followed, a hashed directory searched -
# and not written.
# Then NTFS (J119, tools/mnt-ntfs-test.sh): a volume mkntfs makes and
# ntfs-3g fills, in a partition of type 0x07, read and not written.
# Then TaajFS (J67, j67-taajfs-1, tools/mnt-taajfs-test.sh): a disk of
# files tfstool makes, at /mnt/disk, written, then read and checked by
# tfstool's fsck; with a hibernation image on it, only read.
MNT64_LOG = $(BUILD_DIR)/mnt64.log
EXFATMAKE = fat/target/release/examples/exfatmake
FATTOOL = fat/target/release/examples/fattool
mnt64-test: iso64 cprogs64 tfstool-rs exfatmake
	$(call make-test-disk,$(MNT64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/mnt-test.sh x86_64 $(ISO64_IMG) $(MNT64_LOG).disk $(MNT64_LOG)
	@sh tools/mnt-exfat-test.sh x86_64 $(ISO64_IMG) $(MNT64_LOG).disk $(MNT64_LOG).exfat $(EXFATMAKE) $(KERNEL64_DIR)/scripts $(FATTOOL)
	@sh tools/mnt-ext4-test.sh x86_64 $(ISO64_IMG) $(MNT64_LOG).disk $(MNT64_LOG).ext4 $(KERNEL64_DIR)/scripts
	@sh tools/mnt-ntfs-test.sh x86_64 $(ISO64_IMG) $(MNT64_LOG).disk $(MNT64_LOG).ntfs $(KERNEL64_DIR)/scripts
	@sh tools/mnt-taajfs-test.sh x86_64 $(ISO64_IMG) $(MNT64_LOG).disk $(MNT64_LOG).taajfs $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "mnt64-test passed"

exfatmake:
	cd fat && cargo build --release --features make --example exfatmake --example fattool

# USB sticks at /mnt as they come and go (K78's rest, mnt-usb-1,
# tools/mnt-usb-test.sh): a FAT stick plugged in through QEMU's monitor,
# mounted at /mnt/usb when asked for, read and written; pulled out -
# "nothing in the drive", the mount gone; another plugged in, mounted
# again. The PC only, as usb64-test.
MNTUSB64_LOG = $(BUILD_DIR)/mntusb64.log
mntusb64-test: iso64 user64 cprogs64 tfstool-rs
	$(call make-test-disk,$(MNTUSB64_LOG).disk)
	@sh tools/mnt-usb-test.sh $(ISO64_IMG) $(MNTUSB64_LOG).disk $(MNTUSB64_LOG) $(KERNEL64_DIR)/scripts
	@echo "mntusb64-test passed"

# imaged and disks that go bad (loader-safe-1, tools/loader-safe-test.sh):
# a program on the system disk with a block in a segment that no longer
# matches its checksum - refused, and imaged lives on; a big file while
# memory runs low - NOT_NOW; the disk made to stop answering (QEMU's
# block_set_io_throttle) while imaged copies a paged program, or reads a
# Load's clean image - refused within imaged's stall deadline, imaged
# free at once after; a cold 32 MiB program from a slow disk (2 MB/s) -
# started, imaged saying WORKING; a TaajFS USB stick's bad program
# refused, and a start from the stick stalled ends in bounded time. A
# 256 MiB disk: the programs are 56 MiB. The PC only, as usb64-test.
LOADERSAFE64_LOG = $(BUILD_DIR)/loadersafe64.log
.PHONY: loadersafe64-test
loadersafe64-test: TEST_LIBC_PACKAGE = yes
loadersafe64-test: iso64 user64 cprogs64 libc-package64 tfstool-rs
	$(call make-test-disk,$(LOADERSAFE64_LOG).disk,65536)
	@sh tools/loader-safe-test.sh $(ISO64_IMG) $(LOADERSAFE64_LOG).disk $(LOADERSAFE64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS) $(C_BIN) $(USER_BIN)/imagedask
	@echo "loadersafe64-test passed"

# The same on AArch64 (K168).
MNT_A64_LOG = $(BUILD_DIR)/aarch64/mnt.log
aarch64-mnt-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs exfatmake
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(MNT_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/mnt-test.sh aarch64 $(KERNEL_A64_IMAGE) $(MNT_A64_LOG).disk $(MNT_A64_LOG)
	@sh tools/mnt-exfat-test.sh aarch64 $(KERNEL_A64_IMAGE) $(MNT_A64_LOG).disk $(MNT_A64_LOG).exfat $(EXFATMAKE) $(KERNEL64_DIR)/scripts $(FATTOOL)
	@sh tools/mnt-ext4-test.sh aarch64 $(KERNEL_A64_IMAGE) $(MNT_A64_LOG).disk $(MNT_A64_LOG).ext4 $(KERNEL64_DIR)/scripts
	@sh tools/mnt-ntfs-test.sh aarch64 $(KERNEL_A64_IMAGE) $(MNT_A64_LOG).disk $(MNT_A64_LOG).ntfs $(KERNEL64_DIR)/scripts
	@sh tools/mnt-taajfs-test.sh aarch64 $(KERNEL_A64_IMAGE) $(MNT_A64_LOG).disk $(MNT_A64_LOG).taajfs $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "aarch64-mnt-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The network service, on both machines: ARP, IPv4, ping and UDP against
# a router made by hand (wire-ip.py) and against QEMU's own network
# with this host's sockets behind it (udp-host.py) - two boots each
# (kernel64/scripts/ip-test.sh).
IP64_LOG      = $(BUILD_DIR)/ip64.log
IP_A64_LOG    = $(BUILD_DIR)/aarch64/ip.log
TCP64_LOG     = $(BUILD_DIR)/tcp64.log
TCP_A64_LOG   = $(BUILD_DIR)/aarch64/tcp.log
IPV6_64_LOG   = $(BUILD_DIR)/ipv6-64.log
IPV6_A64_LOG  = $(BUILD_DIR)/aarch64/ipv6.log
HTTP64_LOG    = $(BUILD_DIR)/http64.log
HTTP_A64_LOG  = $(BUILD_DIR)/aarch64/http.log
ip64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(IP64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/ip-test.sh x86_64 $(ISO64_IMG) $(IP64_LOG).disk $(IP64_LOG)
	@echo "ip64-test passed"

# The stateful firewall (K305, kernel64/scripts/firewall-test.sh): the
# machine against a router made by hand (firewall-peer.py) - nothing
# let in that nobody opened, rules that open, reject and keep out, a SYN
# flood that leaves a connection working - then started again, its
# rules read from /etc/firewall.
FIREWALL64_LOG = $(BUILD_DIR)/firewall64.log
firewall64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(FIREWALL64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/firewall-test.sh x86_64 $(ISO64_IMG) $(FIREWALL64_LOG).disk $(FIREWALL64_LOG)
	@echo "firewall64-test passed"

# A DHCP lease's whole life (dhcp-renew-1): the card wired to a DHCP
# server of 30 s leases on this host (kernel64/scripts/dhcp-wire.py) -
# renewed at T1 three times, rebound at T2 unanswered, dropped at its
# end, another address taken (kernel64/scripts/dhcp-renew-test.sh).
DHCP64_LOG    = $(BUILD_DIR)/dhcp64.log
dhcp64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(DHCP64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/dhcp-renew-test.sh $(ISO64_IMG) $(DHCP64_LOG).disk $(DHCP64_LOG)
	@echo "dhcp64-test passed"

aarch64-ip-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(IP_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/ip-test.sh aarch64 $(KERNEL_A64_IMAGE) $(IP_A64_LOG).disk $(IP_A64_LOG)
	@echo "aarch64-ip-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The same, with virtio devices that speak only the modern interface
# (virtio 1.x, K81): on the PC a disk and a card with their legacy half
# switched off, found through their PCI capabilities; on AArch64 virtio
# places of version 2. The drivers must say they spoke it.
MODERN64_LOG  = $(BUILD_DIR)/modern64.log
# (Not aarch64/modern.log: aarch64-test's 'modern' boot writes that, and
# make test64 runs the two at once - each read the other's log.)
MODERN_A64_LOG = $(BUILD_DIR)/aarch64/virtio-modern.log
virtio-modern64-test: iso64 cprogs64 tfstool-rs kernel-aarch64 user-aarch64 cprogs-aarch64
	$(call make-test-disk,$(MODERN64_LOG).disk)
	@VIRTIO_MODERN=1 $(KERNEL64_DIR)/scripts/ip-test.sh x86_64 $(ISO64_IMG) $(MODERN64_LOG).disk $(MODERN64_LOG)
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(MODERN_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@VIRTIO_MODERN=1 $(KERNEL64_DIR)/scripts/ip-test.sh aarch64 $(KERNEL_A64_IMAGE) $(MODERN_A64_LOG).disk $(MODERN_A64_LOG)
endif
	@echo "virtio-modern64-test passed"

tcp64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(TCP64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/tcp-test.sh x86_64 $(ISO64_IMG) $(TCP64_LOG).disk $(TCP64_LOG)
	@echo "tcp64-test passed"

# WireGuard (wireguard-1, kernel64/scripts/wireguard-test.sh): a tunnel
# between the machine and Linux's own WireGuard, in a network namespace
# of the test's (`unshare -rn`, no root): a handshake, ping, 300000
# bytes by TCP, a rekey, roaming, a stranger's handshake dropped, a
# wrong key refused, everything through the tunnel and the kill switch.
# Needs Linux's wireguard module loaded and wireguard-tools' wg (WG=PATH
# if it is not on the PATH): FAILS without them, never skipped.
WIREGUARD64_LOG = $(BUILD_DIR)/wireguard64.log
WG ?= wg
.PHONY: wireguard64-test
wireguard64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(WIREGUARD64_LOG).disk)
	@WG="$(WG)" TFSTOOL=$(CURDIR)/$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/wireguard-test.sh $(ISO64_IMG) $(WIREGUARD64_LOG).disk $(WIREGUARD64_LOG)
	@echo "wireguard64-test passed"

aarch64-tcp-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(TCP_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/tcp-test.sh aarch64 $(KERNEL_A64_IMAGE) $(TCP_A64_LOG).disk $(TCP_A64_LOG)
	@echo "aarch64-tcp-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# TLS with the public web's certificates (tls-2, kernel64/scripts/
# tls-test.sh): tlsget to openssl s_server with an RSA chain and with
# ECDSA chains (P-256 and P-384 leaves), each checked to its root on the
# disk, and an RSA chain refused under the ECDSA root.
TLS64_LOG     = $(BUILD_DIR)/tls64.log
TLS_A64_LOG   = $(BUILD_DIR)/aarch64/tls.log
# tlsserve (tls-3) goes on these disks only: on every test disk it left a
# 12 MiB one 173 blocks free, under TEST_DISK_MIN_FREE (its first run).
# So these disks are the boot tests' size, with room for it. It is one
# of the disk's signed programs, as ssh is below (k106-tests-1): put on
# after, unsigned, the shell started it with no names (K106, k106-2).
tls64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(TLS64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),tlsserve)
	@$(KERNEL64_DIR)/scripts/tls-test.sh x86_64 $(ISO64_IMG) $(TLS64_LOG).disk $(TLS64_LOG)
	@echo "tls64-test passed"

aarch64-tls-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(TLS_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(BOOT_TEST_DISK_BLOCKS),tlsserve)
	@$(KERNEL64_DIR)/scripts/tls-test.sh aarch64 $(KERNEL_A64_IMAGE) $(TLS_A64_LOG).disk $(TLS_A64_LOG)
	@echo "aarch64-tls-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# SSH (K185, ssh-1; kernel64/scripts/ssh-test.sh): the machine's ssh to
# an sshd of the test's own on this host - no root, a free port - an
# unknown host key refused, then taken with accept-new, a command run, a
# key sshd does not have refused. Passed over where there is no sshd
# (SSHD names one). ssh goes on these disks only, as tlsserve does.
SSH64_LOG     = $(BUILD_DIR)/ssh64.log
SSH_A64_LOG   = $(BUILD_DIR)/aarch64/ssh.log
SSHD64_LOG    = $(BUILD_DIR)/sshd64.log
SSHD_A64_LOG  = $(BUILD_DIR)/aarch64/sshd.log
HWCRYPTO64_LOG   = $(BUILD_DIR)/hwcrypto64.log
HWCRYPTO_A64_LOG = $(BUILD_DIR)/aarch64/hwcrypto.log
ssh64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SSH64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),ssh)
	@$(KERNEL64_DIR)/scripts/ssh-test.sh x86_64 $(ISO64_IMG) $(SSH64_LOG).disk $(SSH64_LOG)
	@echo "ssh64-test passed"

# SMB (smb-1, K302): smbfs and the `smb` command against a Samba server
# of the test's own on this host (tools/smb-server.sh - no root, a free
# port): a wrong password refused, a share mounted encrypted and listed,
# a 4 MiB file read (its SHA-256 checked on the host) and written back,
# a write, rename, mkdir and rm seen on the host, a share Samba requires
# encryption on, and a server gone and a server silent mid-read - each a
# clean error, nothing hung. Passed over where there is no smbd
# (SAMBA_ROOT names an unpacked one: the smb-1 journal's testing note).
# x86-64 only: the network boot tests' one machine.
SMB64_LOG     = $(BUILD_DIR)/smb64.log
.PHONY: smb64-test
smb64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SMB64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS))
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/smb-test.sh $(ISO64_IMG) $(SMB64_LOG).disk $(SMB64_LOG)
	@echo "smb64-test passed"

aarch64-ssh-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SSH_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(BOOT_TEST_DISK_BLOCKS),ssh)
	@$(KERNEL64_DIR)/scripts/ssh-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SSH_A64_LOG).disk $(SSH_A64_LOG)
	@echo "aarch64-ssh-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# TheTaaJ's sshd (K185, sshd-2): OpenSSH's ssh on this host logs in to
# it through a forwarded port - a command's output, status and input,
# 300000 bytes through new key exchanges the client asks for, a key not
# let in. sshd and sh are on the disk (signed, from its list); the host
# key and authorized_keys are put there by the script.
sshd64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SSHD64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),sshd)
	@TFSTOOL=$(CURDIR)/$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/sshd-test.sh x86_64 $(ISO64_IMG) $(SSHD64_LOG).disk $(SSHD64_LOG)
	@echo "sshd64-test passed"

aarch64-sshd-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SSHD_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(BOOT_TEST_DISK_BLOCKS),sshd)
	@TFSTOOL=$(CURDIR)/$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/sshd-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SSHD_A64_LOG).disk $(SSHD_A64_LOG)
	@echo "aarch64-sshd-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# A terminal and a shell over SSH (K185 step 2, sshd-3;
# tools/sshpty-test.sh): OpenSSH's ssh -tt from this host, on a terminal
# of this host's, gets the machine's shell on a terminal sshd makes
# (pty-2's Session): its size and a resize, the client's TERM, Ctrl+C,
# exit; and ssh -T with a script runs sh on it.
SSHPTY64_LOG   = $(BUILD_DIR)/sshpty64.log
SSHPTY_A64_LOG = $(BUILD_DIR)/aarch64/sshpty.log
.PHONY: sshpty64-test aarch64-sshpty-test
sshpty64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SSHPTY64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),sshd)
	@TFSTOOL=$(CURDIR)/$(TFSTOOL_RS) tools/sshpty-test.sh x86_64 $(ISO64_IMG) $(SSHPTY64_LOG).disk $(SSHPTY64_LOG)
	@echo "sshpty64-test passed"

aarch64-sshpty-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SSHPTY_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(BOOT_TEST_DISK_BLOCKS),sshd)
	@TFSTOOL=$(CURDIR)/$(TFSTOOL_RS) tools/sshpty-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SSHPTY_A64_LOG).disk $(SSHPTY_A64_LOG)
	@echo "aarch64-sshpty-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The machine's users log in over SSH, each as themselves (K185 steps 5
# and 7, sshd-4 and sshd-k7; tools/sshusers-test.sh): ada, ann and bob
# made with useradd, a key each added with sshkey, the system key ring
# made; the machine's sshd (net.ssh, login.remote and keyring.host
# only) - kept on at boot by the disk's /etc/init/enabled, put here on
# the host (sshd-boot-1) - waits for the ring, then listens on port 22.
# bob over SSH cannot turn it on or off (no init.services, no /etc).
# OpenSSH's ssh from
# this host logs in through logind - ann's command in her home and view,
# an exit status, ann's key as bob, a stranger and an administrator
# refused, bob as himself, ssh -tt's shell, ssh -T's sh, a session ended
# when sshd is killed, and the same host key (keyd's) once init started
# it again. PC only, as every log-in test: AArch64's serial typer has no
# long wait for a log-in's prompts.
SSHUSERS64_LOG = $(BUILD_DIR)/sshusers64.log
.PHONY: sshusers64-test
sshusers64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SSHUSERS64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS))
	$(call put-probe-package,$(SSHUSERS64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-enabled.sh $(SSHUSERS64_LOG).disk sshd
	@sh tools/sshusers-test.sh $(ISO64_IMG) $(SSHUSERS64_LOG).disk $(SSHUSERS64_LOG)
	@echo "sshusers64-test passed"

# A user's sealed home over SSH (K185 steps 6 and 7, logind-2 and
# sshd-k7; the design's row 6; tools/sshkeys-test.sh): a disk with
# per-user keys made as ann's, as user-keys64-test's - and without
# /etc/init/enabled, as a fresh machine (sshd-boot-1): the first boot
# has no sshd; `service enable sshd` there, and the second boot starts
# it with no `service start`; `service disable sshd` in the second, and
# the third has none again. sshd started while
# the system ring is locked waits, then listens on port 22; ann at the
# PC, then `ssh ann@ cat x` reads her sealed file; ann logged out, the
# same command is refused LOCKED (status 1); `ssh -tt ann@` asks her
# password - a wrong one, then hers - and her file is read.
SSHKEYS64_LOG = $(BUILD_DIR)/sshkeys64.log
.PHONY: sshkeys64-test
sshkeys64-test: export TFSTOOL_USER = ann
sshkeys64-test: export TFSTOOL_PASSWORD_FILE = $(SSHKEYS64_LOG).pw
sshkeys64-test: iso64 cprogs64 tfstool-rs
	@printf 'sesame-ann-7\n' > $(SSHKEYS64_LOG).pw
	$(call make-test-disk,$(SSHKEYS64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),,--encrypt=users --user-keys)
	@TFSTOOL=$(CURDIR)/$(TFSTOOL_RS) sh tools/sshkeys-test.sh $(ISO64_IMG) $(SSHKEYS64_LOG).disk $(SSHKEYS64_LOG)
	@rm -f $(SSHKEYS64_LOG).pw
	@echo "sshkeys64-test passed"

# The CPU's cryptographic instructions against the portable code on
# TheTaaJ itself (K181, k181-a64-1): hwcrypto on x86_64's max, and on
# AArch64's cortex-a72 (no SHA512) and max - the AArch64 routines, and
# ID_AA64ISAR0_EL1 as the kernel answers it.
hwcrypto64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(HWCRYPTO64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),hwcrypto)
	@$(KERNEL64_DIR)/scripts/hwcrypto-test.sh x86_64 $(ISO64_IMG) $(HWCRYPTO64_LOG).disk $(HWCRYPTO64_LOG)
	@echo "hwcrypto64-test passed"

# The crypto crate's speed on TheTaaJ (crypto-fast-1): cryptobench under
# KVM with the host's CPU, both on the CPU's instructions and forced
# portable; the rows in build/cryptobench64.log.rows. Numbers to put beside
# the host's (crypto/examples/cryptobench.rs) and `openssl speed`, not a
# test.
CRYPTOBENCH64_LOG = $(BUILD_DIR)/cryptobench64.log
.PHONY: cryptobench64
cryptobench64: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(CRYPTOBENCH64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),cryptobench)
	@TAAJ_CPU=$${TAAJ_CPU:-host} tools/cryptobench-guest.sh $(ISO64_IMG) $(CRYPTOBENCH64_LOG).disk $(CRYPTOBENCH64_LOG)

aarch64-hwcrypto-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(HWCRYPTO_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(BOOT_TEST_DISK_BLOCKS),hwcrypto)
	@$(KERNEL64_DIR)/scripts/hwcrypto-test.sh aarch64 $(KERNEL_A64_IMAGE) $(HWCRYPTO_A64_LOG).disk $(HWCRYPTO_A64_LOG)
	@echo "aarch64-hwcrypto-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# IPv6 (K36, kernel64/scripts/ipv6-test.sh): an address from QEMU's
# router's prefix, pings, TCP and UDP to this host's ::1, from Rust
# (net6check) and from C (cnet six).
ipv6-64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(IPV6_64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/ipv6-test.sh x86_64 $(ISO64_IMG) $(IPV6_64_LOG).disk $(IPV6_64_LOG)
	@echo "ipv6-64-test passed"

aarch64-ipv6-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(IPV6_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/ipv6-test.sh aarch64 $(KERNEL_A64_IMAGE) $(IPV6_A64_LOG).disk $(IPV6_A64_LOG)
	@echo "aarch64-ipv6-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The network benchmark (K53, kernel64/scripts/netbench-test.sh): TCP
# both ways, connections a second, a ping, and loopback - on the PC with
# virtio and with e1000e (KVM where there is one), and on AArch64
# (emulated, 4 MiB each way: TCG moves a few megabytes a second). Each
# measurement is checked to have been made, not how fast; the numbers
# are printed, and kept in the journal.
NETBENCH64_LOG  = $(BUILD_DIR)/netbench64.log
NETBENCH_A64_LOG = $(BUILD_DIR)/aarch64/netbench.log
netbench64-test: iso64 cprogs64 tfstool-rs kernel-aarch64 user-aarch64 cprogs-aarch64
	$(call make-test-disk,$(NETBENCH64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/netbench-test.sh x86_64 $(ISO64_IMG) $(NETBENCH64_LOG).disk $(NETBENCH64_LOG).virtio
	@cp $(NETBENCH64_LOG).disk $(NETBENCH64_LOG).e1000e.disk
	@NIC=e1000e $(KERNEL64_DIR)/scripts/netbench-test.sh x86_64 $(ISO64_IMG) $(NETBENCH64_LOG).e1000e.disk $(NETBENCH64_LOG).e1000e
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(NETBENCH_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/netbench-test.sh aarch64 $(KERNEL_A64_IMAGE) $(NETBENCH_A64_LOG).disk $(NETBENCH_A64_LOG) 4
endif
	@echo "netbench64-test passed"

# Several connections at once (K203, tools/netbench-parallel-test.sh):
# 1, 4 and 8 of them to the host, from it and through loopback, on four
# CPUs - each one's rate, the total, and the CPU the network service
# used meanwhile (one thread: 100% is all it can have). Measured, not
# judged: the numbers are for the journal. NETBENCH_MIB and
# NETBENCH_COUNTS change what is measured.
NETBENCH_PAR64_LOG = $(BUILD_DIR)/netbench-parallel64.log
netbench-parallel64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(NETBENCH_PAR64_LOG).disk)
	@sh tools/netbench-parallel-test.sh $(ISO64_IMG) $(NETBENCH_PAR64_LOG).disk $(NETBENCH_PAR64_LOG) $(KERNEL64_DIR)/scripts $(or $(NETBENCH_MIB),16) "$(or $(NETBENCH_COUNTS),1 4 8)"
	@echo "netbench-parallel64-test passed"

# Many connections at once through the network service's threads (K203
# step 3, tools/netstress-test.sh): netstress's 8 threads of 100
# connections each, half through loopback and half to an echo server on
# this host through the card, every byte checked, one in eight dropped
# half sent - and nothing left over once TIME-WAIT has passed; then
# netinfo says the shards. NETSTRESS_THREADS and NETSTRESS_ROUNDS change
# how many.
NETSTRESS64_LOG = $(BUILD_DIR)/netstress64.log
netstress64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(NETSTRESS64_LOG).disk)
	@sh tools/netstress-test.sh $(ISO64_IMG) $(NETSTRESS64_LOG).disk $(NETSTRESS64_LOG) $(KERNEL64_DIR)/scripts $(or $(NETSTRESS_THREADS),8) $(or $(NETSTRESS_ROUNDS),100)
	@echo "netstress64-test passed"

# K228's step 0: netbench over a tap device, beside a Linux guest in the
# same QEMU (tools/nettap/tap-bench.sh; the tap is made in a network
# namespace of this user's own, no root). TheTaaJ and Linux, each with
# and without vhost-net, NETTAP_MIB each way. Linux is measured only
# when tools/nettap/linux-guest.sh has made its guest (LINUX_DIR). A
# measurement, not in test64: run it under the boots' lock.
NETTAP64_LOG = $(BUILD_DIR)/nettap64.log
NETTAP_MIB  ?= 256
LINUX_DIR   ?= $(HOME)/src/linux-guest
# QUEUES=N (N > 1, K228 step 4): the card gets N queue pairs over a
# multi-queue tap, and TheTaaJ boots a copy of the tests' ISO whose menu
# gives the kernel `nic.queues=N` - nic takes one pair unless told
# (init passes `nic.` words on as the driver's options).
NETTAP64_DIR = $(BUILD_DIR)/nettap64
NETTAP64_ISO = $(if $(filter-out 0 1,$(QUEUES)),$(NETTAP64_DIR)/queues.iso,$(ISO64_IMG))
.PHONY: netbench-tap64 nettap-iso64
nettap-iso64: iso64
	@rm -rf $(NETTAP64_DIR) && mkdir -p $(NETTAP64_DIR) && cp -r $(ISO64_DIR) $(NETTAP64_DIR)/iso
	@printf '%s\n' '# netbench-tap64 with QUEUES=$(QUEUES) (K228 step 4): every self-test, and nic.queues' \
	    'timeout 0' 'entry TheTaaJ | default | nic.queues=$(QUEUES)' > $(NETTAP64_DIR)/iso/kernel/menu.cfg
	@TZ=UTC0 mcopy -o -i $(NETTAP64_DIR)/iso/efiboot.img $(NETTAP64_DIR)/iso/kernel/menu.cfg ::/kernel/menu.cfg
	@$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img --append 2 0xef $(NETTAP64_DIR)/iso/efiboot.img -o $(NETTAP64_DIR)/queues.iso $(NETTAP64_DIR)/iso > /dev/null
	@rm -rf $(NETTAP64_DIR)/iso
netbench-tap64: iso64 cprogs64 tfstool-rs $(if $(filter-out 0 1,$(QUEUES)),nettap-iso64)
	$(call make-test-disk,$(NETTAP64_LOG).disk)
	@for vhost in off on; do \
		cp $(NETTAP64_LOG).disk $(NETTAP64_LOG).$$vhost.disk && \
		VHOST=$$vhost tools/nettap/tap-bench.sh taaj $(NETTAP64_LOG).taaj.$$vhost $(NETTAP64_ISO) $(NETTAP64_LOG).$$vhost.disk $(NETTAP_MIB) || exit 1; \
		if [ -r $(LINUX_DIR)/initramfs ]; then \
			LINUX_DIR=$(LINUX_DIR) VHOST=$$vhost tools/nettap/tap-bench.sh linux $(NETTAP64_LOG).linux.$$vhost $(NETTAP_MIB) || exit 1; \
		fi; \
	done
	@echo "netbench-tap64 done"

# The web server: httpd on the machine, curl and sockets on this host
# (kernel64/scripts/http-test.sh). The test disk has the site, and a
# file of 1 MiB to be fetched and compared byte for byte.
define make-http-disk
	$(call put-site,$(1))
	@head -c 1048576 /dev/urandom > $(1).big && $(TFSTOOL_RS) put $(1) www/big.bin $(1).big > /dev/null
endef
http64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(HTTP64_LOG).disk,$(HTTP_DISK_BLOCKS))
	$(call make-http-disk,$(HTTP64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/http-test.sh x86_64 $(ISO64_IMG) $(HTTP64_LOG).disk $(HTTP64_LOG) $(SITE_DIR) $(HTTP64_LOG).disk.big
	@echo "http64-test passed"

aarch64-http-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(HTTP_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(HTTP_DISK_BLOCKS))
	$(call make-http-disk,$(HTTP_A64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/http-test.sh aarch64 $(KERNEL_A64_IMAGE) $(HTTP_A64_LOG).disk $(HTTP_A64_LOG) $(SITE_DIR) $(HTTP_A64_LOG).disk.big
	@echo "aarch64-http-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The screen and the pointer (journal entry 066): a line typed and the
# pointer moved and clicked - the PS/2 mouse on the PC; on AArch64 a
# ramfb screen with a virtio keyboard, mouse and tablet - and the
# screen read back for the arrow.
SCREEN64_LOG   = $(BUILD_DIR)/screen64.log
SCREEN_A64_LOG = $(BUILD_DIR)/aarch64/screen.log

screen64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SCREEN64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/screen-test.sh x86_64 $(ISO64_IMG) $(SCREEN64_LOG).disk $(SCREEN64_LOG)
	@echo "screen64-test passed"

# A scale per monitor, windows drawn sharp at it, placed and moved across
# monitors, a monitor taken away, and a file dropped on a window as the
# file itself (K232, K233: desktop-k232-1). One boot, a virtio GPU of two
# outputs (the first 2560x1440, doubled); `sharp` draws at its monitor's
# scale and takes dropped files; /k232/note.txt is the file dropped.
MONITORS64_LOG = $(BUILD_DIR)/monitors64.log
monitors64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(MONITORS64_LOG).disk,,sharp)
	@printf 'Dropped as a file, K233' > $(MONITORS64_LOG).note && $(TFSTOOL_RS) mkdir $(MONITORS64_LOG).disk k232 > /dev/null \
	    && $(TFSTOOL_RS) put $(MONITORS64_LOG).disk k232/note.txt $(MONITORS64_LOG).note > /dev/null
	@$(KERNEL64_DIR)/scripts/monitors-test.sh $(ISO64_IMG) $(MONITORS64_LOG).disk $(MONITORS64_LOG)
	@echo "monitors64-test passed"

# DISCARD (J117, TRIM) through virtio-blk, NVMe and AHCI: three disks
# beside the system's, a range discarded on each, the images read back.
DISCARD64_LOG = $(BUILD_DIR)/discard64.log
discard64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(DISCARD64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/discard-test.sh $(ISO64_IMG) $(DISCARD64_LOG).disk $(DISCARD64_LOG)
	@echo "discard64-test passed"

# An encrypted TaajFS volume (K184, version 21, tools/tfscrypt-test.sh):
# made on the host with a key file, on a second disk; opened on TheTaaJ
# with that key (another refused), read and written, mounted again and
# read back; then read back here with the key, fsck'd clean, refused
# without it, and searched for anything in the clear.
# Snapshots, a writable clone and a roll back (J114, snap-2,
# tools/snapshot-test.sh): on two CPUs, a plain and an encrypted volume
# made here, a snapshot, an update, a clone written in and a roll back
# keeping the update there; read back here, fsck'd clean.
SNAPSHOT64_LOG  = $(BUILD_DIR)/snapshot64.log
SNAPSHOT_A64_LOG = $(BUILD_DIR)/aarch64/snapshot.log
snapshot64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SNAPSHOT64_LOG).disk)
	@sh tools/snapshot-test.sh x86_64 $(ISO64_IMG) $(SNAPSHOT64_LOG).disk $(SNAPSHOT64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "snapshot64-test passed"

# Backups and restores (K303, backup-1, tools/backup-test.sh): three boots
# of one system disk - backups to a FAT disk, restored whole and alone and
# compared, a power cut in the middle of a third, a chunk changed on the
# disk found and mended, a restore over the original, a prune; then to an
# ext4 disk - and the repositories read on this host by
# tools/backup-read.py, written from the format's document alone. The PC
# only: the AArch64 image's fault boots are over its 16 MiB (TheKernel
# 380971ba on stack-batch-2 fixes that); `backup` is in both images.
BACKUP64_LOG = $(BUILD_DIR)/backup64.log
.PHONY: backup64-test backup-host-test
backup64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(BACKUP64_LOG).disk,131072)
	@sh tools/backup-test.sh $(ISO64_IMG) $(BACKUP64_LOG).disk $(BACKUP64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "backup64-test passed"

# The backup crate's tests (in kernel64-test's list too), and a repository
# written here by the crate read by tools/backup-read.py.
backup-host-test:
	cd backup && cargo test --release
	@sh tools/backup-host-test.sh

aarch64-snapshot-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SNAPSHOT_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@sh tools/snapshot-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SNAPSHOT_A64_LOG).disk $(SNAPSHOT_A64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "aarch64-snapshot-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# A volume made smaller while mounted (J118, shrink-1,
# tools/shrink-test.sh): on two CPUs, the system disk grown here and
# filled so a file, a snapshot and a clone reach past where it will end;
# shrinkfs moves them below and makes it smaller there; read back here,
# fsck'd clean.
SHRINK64_LOG  = $(BUILD_DIR)/shrink64.log
SHRINK_A64_LOG = $(BUILD_DIR)/aarch64/shrink.log
shrink64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SHRINK64_LOG).disk)
	@sh tools/shrink-test.sh x86_64 $(ISO64_IMG) $(SHRINK64_LOG).disk $(SHRINK64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "shrink64-test passed"

aarch64-shrink-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SHRINK_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@sh tools/shrink-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SHRINK_A64_LOG).disk $(SHRINK_A64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "aarch64-shrink-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

TFSCRYPT64_LOG  = $(BUILD_DIR)/tfscrypt64.log
TFSCRYPT_A64_LOG = $(BUILD_DIR)/aarch64/tfscrypt.log
tfscrypt64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(TFSCRYPT64_LOG).disk)
	@sh tools/tfscrypt-test.sh x86_64 $(ISO64_IMG) $(TFSCRYPT64_LOG).disk $(TFSCRYPT64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "tfscrypt64-test passed"

# Programs a user builds (K106's rest, k106-dev-1): a developer key in
# bob's own ring, trusted by an administrator for him alone; devsign's
# list and the shell's grant (tools/devkeys-test.sh: two boots). On the
# PC only, as every log-in test (users64, user-keys64, crypt-root64):
# AArch64's serial typer has no long wait for a log-in's prompts.
DEVKEYS64_LOG = $(BUILD_DIR)/devkeys64.log
.PHONY: devkeys64-test
devkeys64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(DEVKEYS64_LOG).disk)
	@sh tools/devkeys-test.sh $(ISO64_IMG) $(DEVKEYS64_LOG).disk $(DEVKEYS64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "devkeys64-test passed"

# The release key (K106's rest, pkg::release): a test disk made by a
# build given TAAJ_RELEASE_KEY and TAAJ_RELEASE_ROOT, with a root and a
# line key made for this test alone (never a real release's, and gone
# when it passes); the shell's check through the root's certificate,
# then with the line's key revoked (tools/release-test.sh: two boots).
RELEASE64_LOG  = $(BUILD_DIR)/release64.log
RELEASE64_KEYS = $(BUILD_DIR)/release64.keys
.PHONY: release64-test release64-disk
release64-test: iso64 cprogs64 tfstool-rs
	@rm -rf $(RELEASE64_KEYS) && mkdir -p $(RELEASE64_KEYS)
	@$(PKGTOOL) key $(RELEASE64_KEYS)/root > /dev/null && $(PKGTOOL) key $(RELEASE64_KEYS)/line > /dev/null
	@$(PKGTOOL) certify $(RELEASE64_KEYS)/line.cert --key $(RELEASE64_KEYS)/root.seed --line test $(RELEASE64_KEYS)/line.pub > /dev/null
	@$(MAKE) --no-print-directory release64-disk TAAJ_RELEASE_KEY=$(RELEASE64_KEYS)/line TAAJ_RELEASE_ROOT=$(RELEASE64_KEYS)/root.pub
	@sh tools/release-test.sh $(ISO64_IMG) $(RELEASE64_LOG).disk $(RELEASE64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS) $(PKGTOOL) $(RELEASE64_KEYS)
	@rm -rf $(RELEASE64_KEYS)
	@echo "release64-test passed"
release64-disk:
	$(call make-test-disk,$(RELEASE64_LOG).disk)

# System updates (J100's updater, pkg::system): a release test disk as
# release64-test's (keys made for this test alone, gone when it passes),
# its cat and ls updated on TheTaaJ by `pkg system update` from
# repositories the script puts on the disk - the release key's packages
# alone taken, rolled back by hand and by pkgboot, whole after a cut
# (tools/sysupdate-test.sh: ten boots - a program the release's list
# adds too - and one of a development disk, which refuses a system
# update as no release-built disk). pkg goes on as one of the disk's
# packages too.
SYSUPDATE64_LOG  = $(BUILD_DIR)/sysupdate64.log
SYSUPDATE64_KEYS = $(BUILD_DIR)/sysupdate64.keys
.PHONY: sysupdate64-test sysupdate64-disk sysupdate64-devdisk
sysupdate64-test: iso64 cprogs64 tfstool-rs
	@rm -rf $(SYSUPDATE64_KEYS) && mkdir -p $(SYSUPDATE64_KEYS)
	@for name in root line line2 dev; do $(PKGTOOL) key $(SYSUPDATE64_KEYS)/$$name > /dev/null || exit 1; done
	@for name in line line2; do $(PKGTOOL) certify $(SYSUPDATE64_KEYS)/$$name.cert --key $(SYSUPDATE64_KEYS)/root.seed --line test $(SYSUPDATE64_KEYS)/$$name.pub > /dev/null || exit 1; done
	@$(MAKE) --no-print-directory sysupdate64-disk TAAJ_RELEASE_KEY=$(SYSUPDATE64_KEYS)/line TAAJ_RELEASE_ROOT=$(SYSUPDATE64_KEYS)/root.pub
	@$(MAKE) --no-print-directory sysupdate64-devdisk TAAJ_RELEASE_KEY= TAAJ_RELEASE_ROOT=
	@sh tools/sysupdate-test.sh $(ISO64_IMG) $(SYSUPDATE64_LOG).disk $(SYSUPDATE64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS) $(PKGTOOL) $(SYSUPDATE64_KEYS) $(SYSUPDATE64_LOG).devdisk
	@rm -rf $(SYSUPDATE64_KEYS) $(SYSUPDATE64_LOG).devdisk*
	@echo "sysupdate64-test passed"
sysupdate64-disk:
	$(call make-test-disk,$(SYSUPDATE64_LOG).disk,,pkg)
# A development disk (the tree's own key, as `make run64`'s), for the
# refusal "system updates need a release-built disk" (j100-updater-2).
sysupdate64-devdisk:
	$(call make-test-disk,$(SYSUPDATE64_LOG).devdisk,,pkg)

# sysupdate64-test's on AArch64 (j100-updater-2): the same script, booted
# through tools/on-aarch64.sh (qemu-boot.sh's interface on
# aarch64-boot.sh; the shim given to the script as its SCRIPTS).
SYSUPDATE_A64_LOG  = $(BUILD_DIR)/aarch64/sysupdate.log
SYSUPDATE_A64_KEYS = $(BUILD_DIR)/aarch64/sysupdate.keys
.PHONY: aarch64-sysupdate-test aarch64-sysupdate-disk aarch64-sysupdate-devdisk
aarch64-sysupdate-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@rm -rf $(SYSUPDATE_A64_KEYS) && mkdir -p $(SYSUPDATE_A64_KEYS)
	@for name in root line line2 dev; do $(PKGTOOL) key $(SYSUPDATE_A64_KEYS)/$$name > /dev/null || exit 1; done
	@for name in line line2; do $(PKGTOOL) certify $(SYSUPDATE_A64_KEYS)/$$name.cert --key $(SYSUPDATE_A64_KEYS)/root.seed --line test $(SYSUPDATE_A64_KEYS)/$$name.pub > /dev/null || exit 1; done
	@$(MAKE) --no-print-directory aarch64-sysupdate-disk TAAJ_RELEASE_KEY=$(SYSUPDATE_A64_KEYS)/line TAAJ_RELEASE_ROOT=$(SYSUPDATE_A64_KEYS)/root.pub
	@$(MAKE) --no-print-directory aarch64-sysupdate-devdisk TAAJ_RELEASE_KEY= TAAJ_RELEASE_ROOT=
	@sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-sysupdate $(CURDIR)/tools/sysupdate-test.sh $(KERNEL_A64_IMAGE) \
	    $(SYSUPDATE_A64_LOG).disk $(SYSUPDATE_A64_LOG) $(BUILD_DIR)/aarch64/shim-sysupdate $(TFSTOOL_RS) $(PKGTOOL) $(SYSUPDATE_A64_KEYS) $(SYSUPDATE_A64_LOG).devdisk
	@rm -rf $(SYSUPDATE_A64_KEYS) $(SYSUPDATE_A64_LOG).devdisk*
	@echo "aarch64-sysupdate-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif
aarch64-sysupdate-disk:
	$(call make-test-disk-from,$(SYSUPDATE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),,pkg)
aarch64-sysupdate-devdisk:
	$(call make-test-disk-from,$(SYSUPDATE_A64_LOG).devdisk,$(A64_USER_BIN),$(C_A64_BIN),,pkg)

aarch64-tfscrypt-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(TFSCRYPT_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@sh tools/tfscrypt-test.sh aarch64 $(KERNEL_A64_IMAGE) $(TFSCRYPT_A64_LOG).disk $(TFSCRYPT_A64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@echo "aarch64-tfscrypt-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# crypt-restart64-test's on AArch64 (k109key-1): its variables are by it.
aarch64-crypt-restart-test: export TFSTOOL_USER = ann
aarch64-crypt-restart-test: export TFSTOOL_PASSWORD_FILE = $(CRYPT_RESTART_A64_LOG).pw
aarch64-crypt-restart-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@printf 'sesame-ann-7\n' > $(CRYPT_RESTART_A64_LOG).pw
	$(call make-test-disk-from,$(CRYPT_RESTART_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),,,--encrypt=users)
	@sh tools/crypt-restart-test.sh aarch64 $(KERNEL_A64_IMAGE) $(CRYPT_RESTART_A64_LOG).disk $(CRYPT_RESTART_A64_LOG) $(KERNEL64_DIR)/scripts $(TFSTOOL_RS)
	@rm -f $(CRYPT_RESTART_A64_LOG).pw
	@echo "aarch64-crypt-restart-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# Names of 255 bytes on TheTaaJ (J118, names255-2): the file protocol's
# version 2 through libc (clong, built for this test alone: not on every
# disk) and the shell, the disk read back on the host.
# cwindow64-test (c-window-1, K235's step 2): a window from C - libc's
# taaj/window.h through cwindow (libc/programs/cwindow.c, built for this
# test alone), opened, drawn, resized and closed on the desktop; both
# screens checked (cwindow-check.py).
CWINDOW64_LOG = $(BUILD_DIR)/cwindow64.log
.PHONY: cwindow64-test
cwindow64-test: iso64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(LIBC_DIR)/programs/cwindow.c -o $(C_BIN)/cwindow.o
	@ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/cwindow.o $(LIBC_A) -o $(C_BIN)/cwindow
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/cwindow-test.sh $(ISO64_IMG) $(CWINDOW64_LOG).disk $(CWINDOW64_LOG) $(C_BIN)/cwindow
	@echo "cwindow64-test passed"
else
	@echo "FAIL: cwindow needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# clipboard64-test (clipboard-libc-1): copy and paste from C - libc's
# taaj/window.h through clipcheck (libc/programs/clipcheck.c, built for
# this test alone): an empty clipboard pasted, an empty cut, 70000 bytes
# cut to the clipboard's 65535 at a character's edge, text from one
# window to another, then to the terminal's shell (clipboard-test.sh).
CLIPBOARD64_LOG = $(BUILD_DIR)/clipboard64.log
.PHONY: clipboard64-test
clipboard64-test: iso64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(LIBC_DIR)/programs/clipcheck.c -o $(C_BIN)/clipcheck.o
	@ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/clipcheck.o $(LIBC_A) -o $(C_BIN)/clipcheck
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/clipboard-test.sh $(ISO64_IMG) $(CLIPBOARD64_LOG).disk $(CLIPBOARD64_LOG) $(C_BIN)/clipcheck
	@echo "clipboard64-test passed"
else
	@echo "FAIL: clipcheck needs clang and lld (sudo apt install clang lld)"; exit 1
endif

LONGNAMES64_LOG = $(BUILD_DIR)/longnames64.log
longnames64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(C_BIN)
	@clang $(TAAJ_CFLAGS) -c $(LIBC_DIR)/programs/clong.c -o $(C_BIN)/clong.o
	@ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/clong.o $(LIBC_A) -o $(C_BIN)/clong
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/longnames-test.sh $(ISO64_IMG) $(LONGNAMES64_LOG).disk $(LONGNAMES64_LOG) $(USER_BIN) $(C_BIN)/clong
	@echo "longnames64-test passed"
else
	@echo "clang not found: longnames64-test is not run"
endif

# TRIM, quotas and growth on TheTaaJ (fstools-1): quota and libc's
# quotactl (cquota, built for this test alone) with a write past the
# limit, fstrim, and growfs on a disk the host made 4 MiB bigger.
FSTOOLS64_LOG = $(BUILD_DIR)/fstools64.log
fstools64-test: iso64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call make-test-disk,$(FSTOOLS64_LOG).disk)
	@clang $(TAAJ_CFLAGS) -c $(LIBC_DIR)/programs/cquota.c -o $(C_BIN)/cquota.o
	@ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/cquota.o $(LIBC_A) -o $(C_BIN)/cquota
	$(call sign-disk-for,$(FSTOOLS64_LOG).disk,cquota=$(C_BIN)/cquota)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/fstools-test.sh $(ISO64_IMG) $(FSTOOLS64_LOG).disk $(FSTOOLS64_LOG) $(C_BIN)/cquota
	@echo "fstools64-test passed"
else
	@echo "clang not found: fstools64-test is not run"
endif

# TRIM through the file service (J117, trim-2): the system's disk, with
# discard=unmap, on virtio-blk and on NVMe; a 2 MiB file copied, both
# deleted, and the blocks they took read back as zeros on the host.
TRIMDISK64_LOG = $(BUILD_DIR)/trimdisk64.log
# The scrub (J116, copies-2): a disk with copies, two metadata blocks
# damaged on the host; read whole on TheTaaJ, mended by scrub, clean.
SCRUB64_LOG = $(BUILD_DIR)/scrub64.log
scrub64-test: iso64 user64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) tools/scrub-test.sh $(ISO64_IMG) $(SCRUB64_LOG).disk $(SCRUB64_LOG) $(USER_BIN)
	@echo "scrub64-test passed"

# K168 (k168-3): the same scrub on AArch64 - tools/scrub-test.sh
# unchanged but for where it finds qemu-boot.sh ($TEST_SCRIPTS), booted
# through tools/on-aarch64.sh's shim: the damaged disk on the virt
# machine's PCIe (virtio-blk-pci, as the script gives it), cat and scrub
# built for AArch64.
SCRUB_A64_LOG = $(BUILD_DIR)/aarch64/scrub.log
aarch64-scrub-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-scrub $(CURDIR)/tools/scrub-test.sh $(KERNEL_A64_IMAGE) $(SCRUB_A64_LOG).disk $(SCRUB_A64_LOG) $(A64_USER_BIN)
	@echo "aarch64-scrub-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

trimdisk64-test: iso64 user64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/trimdisk-test.sh $(ISO64_IMG) $(TRIMDISK64_LOG).disk $(TRIMDISK64_LOG) $(USER_BIN)
	@echo "trimdisk64-test passed"

# The screen's mode changed (K217): QEMU's standard VGA, its driver
# bochs, `mode 800x600` and `mode 1280x800`, the screen saved each time.
MODE64_LOG = $(BUILD_DIR)/mode64.log
mode64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(MODE64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/mode-test.sh $(ISO64_IMG) $(MODE64_LOG).disk $(MODE64_LOG)
	@echo "mode64-test passed"

aarch64-screen-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SCREEN_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/screen-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SCREEN_A64_LOG).disk $(SCREEN_A64_LOG)
	@echo "aarch64-screen-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# Windows (journal entry 067): counter's window opened, clicked, typed
# into and closed by its close box; the focus given back to the
# terminal, and the terminal dragged by its title bar - on the PC with
# the PS/2 mouse, on AArch64 with a virtio tablet.
GUI64_LOG   = $(BUILD_DIR)/gui64.log
GUI_A64_LOG = $(BUILD_DIR)/aarch64/gui.log
# A touchscreen (touch-2, K232): QEMU's virtio multitouch device on
# AArch64, fingers sent through QMP - a tap, a long press, two fingers
# scrolling, a drag - made into clicks and the wheel by the display.
TOUCH_A64_LOG = $(BUILD_DIR)/aarch64/touch.log

# The desktop benchmark (K114): one composition of the screen, a window
# dragged a pixel at a time, and key to screen with four busy programs -
# on 1 CPU and on 4. The numbers are printed; the test checks they were
# measured, not how fast (deskbench-test.sh).
DESKBENCH64_LOG = $(BUILD_DIR)/deskbench64.log
deskbench64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(DESKBENCH64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/deskbench-test.sh $(ISO64_IMG) $(DESKBENCH64_LOG).disk $(DESKBENCH64_LOG)
	@echo "deskbench64-test passed"

# Programs' 3D contexts on the host's GPU (K229, k229-virgl-1):
# virglcheck on a virtio GPU with VIRGL (tools/virgl-test.sh). Only with
# TAAJ_GPU (above): where the host cannot give the device - no render
# node, a QEMU without it, TAAJ_GPU=no - it is skipped and says so, and
# passes; TAAJ_GPU=yes makes it run, and fail if the host cannot.
VIRGL64_LOG = $(BUILD_DIR)/virgl64.log
.PHONY: virgl64-test virgl64-run
# (Decided when it runs, not when the Makefile is read: TAAJ_GPU_ON asks
# QEMU, and every other make would pay for it.)
virgl64-test:
	@$(if $(TAAJ_GPU_ON),$(MAKE) --no-print-directory virgl64-run,echo "virgl64-test skipped: the host gives no virtio-gpu-gl (TAAJ_GPU=$(TAAJ_GPU); render node: $(or $(TAAJ_GPU_NODE),none); QEMU's device: $(or $(TAAJ_GPU_QEMU),no)) - make gpu-host-check says why")
# Mesa's virgl (glspin's frame on the GPU against softpipe's) only when
# Mesa is built already (make mesa64), as run-disk: its first build is
# long. Then a 48 MiB disk, glspin being 13 MB.
# Signed (sign-disk-for): the shell grants glspin its manifest's names -
# gpu3d - only then.
VIRGL64_GLSPIN = $(wildcard $(MESA_X86_DIR)/glspin)
# k229-blend-1: /blend.taaj, the script the test sources - a GPU window,
# then (after a headless softpipe run of about a second, so that the GPU
# one's window is surely open first) a smaller softpipe one over it.
VIRGL64_BLEND = printf '%s\n' 'glspin --still --mark-memory &' 'GALLIUM_DRIVER=softpipe glspin --headless --frames 300 /tmp/wait.ppm' \
	    'GALLIUM_DRIVER=softpipe glspin --still --size 240x160 &' > $(VIRGL64_LOG).blend \
	&& $(TFSTOOL_RS) put $(VIRGL64_LOG).disk blend.taaj $(VIRGL64_LOG).blend > /dev/null
# k229-blend-2: /tex.taaj - glspin drawn by softpipe in a window and the
# search window over it, then (after 6 s - `forever for 600` spins 600
# ticks - while the test takes the screen with windows composed on the
# CPU) windows' memory kept as the GPU's textures again, and 6 s more
# for the second picture.
VIRGL64_TEX = printf '%s\n' 'GALLIUM_DRIVER=softpipe glspin --still &' 'search &' 'forever for 600' \
	    'display bench textures on' 'forever for 600' > $(VIRGL64_LOG).tex \
	&& $(TFSTOOL_RS) put $(VIRGL64_LOG).disk tex.taaj $(VIRGL64_LOG).tex > /dev/null
virgl64-run: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(VIRGL64_LOG).disk,$(if $(VIRGL64_GLSPIN),12288),$(if $(VIRGL64_GLSPIN),search))
	$(if $(VIRGL64_GLSPIN),@$(call put-program,$(VIRGL64_LOG).disk,glspin,$(VIRGL64_GLSPIN)),@echo "virgl64-test: Mesa not built (make mesa64): glspin's frame on the GPU left out")
	$(if $(VIRGL64_GLSPIN),$(call sign-disk-for,$(VIRGL64_LOG).disk,glspin=$(VIRGL64_GLSPIN)))
	$(if $(VIRGL64_GLSPIN),@$(VIRGL64_BLEND))
	$(if $(VIRGL64_GLSPIN),@$(VIRGL64_TEX))
	@TAAJ_GPU_DEVICE="$(TAAJ_GPU_DEVICE)" TAAJ_GPU_HEADLESS="$(TAAJ_GPU_HEADLESS)" TAAJ_GPU_ENV="$(TAAJ_GPU_ENV)" \
	    GLSPIN=$(if $(VIRGL64_GLSPIN),yes) \
	    tools/virgl-test.sh $(ISO64_IMG) $(VIRGL64_LOG).disk $(VIRGL64_LOG)
	@echo "virgl64-test passed"

# The composition benchmark (k229-measure-1, K229's step 2): the display
# composes at 1024x768, 1920x1080 and 2560x1440 on QEMU's VGA
# and on a virtio GPU, each frame timed, the windows solid and
# translucent - the software baseline the GPU's steps are compared with.
# Not part of test64: a measurement (compose-bench.sh). One screen:
# COMPOSE_BOOTS=vga-1920; emulated: TAAJ_ACCEL=tcg.
COMPOSEBENCH64_LOG = $(BUILD_DIR)/composebench64.log
composebench64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(COMPOSEBENCH64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/compose-bench.sh $(ISO64_IMG) $(COMPOSEBENCH64_LOG).disk $(COMPOSEBENCH64_LOG)
	@echo "composebench64-test passed"

# The desktop's frames (gui-fast-1): a terminal scrolling 20000 lines,
# each frame timed; an editor's first frame, its pages and letters from
# key to frame; calc from the menu's start to its first frame. Not part
# of test64: a measurement (tools/guibench.sh), as deskbench64-test.
GUIBENCH64_LOG = $(BUILD_DIR)/guibench64.log
guibench64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(GUIBENCH64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) KERNEL64_DIR=$(KERNEL64_DIR) tools/guibench.sh $(ISO64_IMG) $(GUIBENCH64_LOG).disk $(GUIBENCH64_LOG)
	@echo "guibench64-test passed"

# gui64-test's disk (stack-batch-2): 48 MiB, not TEST_DISK_BLOCKS' 32.
# Its programs - every disk program, the five APP_PROGRAMS and
# wallcheck, and the C programs - came to 31480480 bytes in
# stack-batch-2 (29606952 on main before it; crypto-fast-1/2's crypto at
# opt-level 3 took 1.28 MB of the 1.87), and pkgtool stopped installing
# them: "bin/xargs: no free blocks". The site, the input methods'
# dictionary and the packages go on after them.
# 80 MiB since mak-hand-1: every MaK-WSL branch together put its
# programs past 32 MiB (TEST_DISK_BLOCKS's note).
GUI64_DISK_BLOCKS = 20480
gui64-test: iso64 cprogs64 taajui64 tfstool-rs
	@# A test disk (TEST_DISK_BLOCKS, 32 MiB since night-c1): the input
	@# method, gldemo, browse, clock and calendar (APP_PROGRAMS, about
	@# 0.5 MB each but gldemo) and the site's pages go on this disk, more
	@# than on any other. 16 MiB left 158 blocks free of the 160 asked
	@# for (night-b5's journal entry). The kana method's words are not
	@# here (languages64-test has them): kana converts a word at a time.
	@# wallcheck: the sealed-wallpaper check (desktop-basics-1 round 2).
	@# Its own size, GUI64_DISK_BLOCKS (stack-batch-2): 48 MiB.
	$(call make-test-disk,$(GUI64_LOG).disk,$(GUI64_DISK_BLOCKS),ime gldemo browse clock calendar wallcheck widgets)
	$(call put-site,$(GUI64_LOG).disk)
	@# The input methods' dictionary (k234-2), where put-fonts.sh puts it.
	@$(TFSTOOL_RS) mkdir $(GUI64_LOG).disk fonts > /dev/null 2>&1; $(TFSTOOL_RS) mkdir $(GUI64_LOG).disk fonts/ime > /dev/null 2>&1; $(TFSTOOL_RS) put $(GUI64_LOG).disk fonts/ime/unihan.imedict imedict/data/unihan.imedict > /dev/null
	@# pcounter, the package with a menu entry (j99-system-1), first: it
	@# writes packages/active whole, where put-notes' put-store-package
	@# adds its line to what is there.
	$(call put-menu-package,$(GUI64_LOG).disk,$(USER_BIN))
	@# notes, libtaajui's demo (k275-capi-1): gui-test.sh's last step.
	$(call put-notes,$(GUI64_LOG).disk,$(C_BIN)/notes)
	$(call put-open-files,$(GUI64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/gui-test.sh x86_64 $(ISO64_IMG) $(GUI64_LOG).disk $(GUI64_LOG)
	@echo "gui64-test passed"

# The browser on the web (browse-3): `browse` fetching pages, a sheet, a
# picture and a form's answer from a server on this host (browse-host.py,
# over QEMU's own network), following a redirect to a chunked page, and
# refusing a body too big, an answer too slow and a redirect loop; then
# a page over HTTPS from openssl s_server, its chain checked up to the
# tls crate's test root (put in /etc/tls by the script, with taaj.test in
# /etc/hosts). x86_64 only: the AArch64 machine's display and network
# are tested on their own (aarch64-gui-test, aarch64-http-test).
BROWSE64_LOG = $(BUILD_DIR)/browse64.log
browse64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(BROWSE64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),browse)
	@$(KERNEL64_DIR)/scripts/browse-test.sh $(ISO64_IMG) $(BROWSE64_LOG).disk $(BROWSE64_LOG) $(SITE_DIR)
	@echo "browse64-test passed"

aarch64-gui-test: kernel-aarch64 user-aarch64 cprogs-aarch64 taajui-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@# widgets (widgets-1): the toolkit's elements, gui-test's last boot.
	$(call make-test-disk-from,$(GUI_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),,widgets)
	$(call put-menu-package,$(GUI_A64_LOG).disk,$(A64_USER_BIN))
	$(call put-notes,$(GUI_A64_LOG).disk,$(C_A64_BIN)/notes)
	$(call put-open-files,$(GUI_A64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/gui-test.sh aarch64 $(KERNEL_A64_IMAGE) $(GUI_A64_LOG).disk $(GUI_A64_LOG)
	@echo "aarch64-gui-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

aarch64-touch-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(TOUCH_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/touch-test.sh $(KERNEL_A64_IMAGE) $(TOUCH_A64_LOG).disk $(TOUCH_A64_LOG)
	@echo "aarch64-touch-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# The text editor (journal entry 068): a new file typed and saved, the
# 300-line `long` paged through and changed, a click and the close box;
# then the files read back off the test disk and compared on the host.
EDIT64_LOG   = $(BUILD_DIR)/edit64.log
EDIT_A64_LOG = $(BUILD_DIR)/aarch64/edit.log

edit64-test: iso64 cprogs64 tfstool-rs
	@# 16 MiB, BOOT_TEST_DISK_BLOCKS: with greet (an application,
	@# APP_PROGRAMS) the 12 MiB disk had 141 blocks free beside term-3's
	@# and shell-6's programs, below TEST_DISK_MIN_FREE (toolkit-1's
	@# journal entry, bug 3).
	$(call make-test-disk,$(EDIT64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),greet)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/edit-test.sh x86_64 $(ISO64_IMG) $(EDIT64_LOG).disk $(EDIT64_LOG)
	@echo "edit64-test passed"

# An application's own boot test (app-template-1): `make app64-test
# APP=NAME`, for an application tools/new-app.py made - a test disk with
# NAME on it (a Rust one as edit64-test puts greet; a C one in /bin and
# signed, as put-notes puts notes), booted by tools/app-tests/NAME-test.sh,
# which the tool wrote with the application and which changes with it.
# Not in test64: each application's author runs their own.
APP64_LOG = $(BUILD_DIR)/app64-$(APP).log
# What APP is, checked as make reads this - before the system is built
# for it, so that a name mistyped costs nothing.
ifneq ($(filter app64-test,$(MAKECMDGOALS)),)
ifeq ($(APP),)
$(error usage: make app64-test APP=NAME - an application tools/new-app.py made)
endif
ifeq ($(wildcard tools/app-tests/$(APP)-test.sh),)
$(error app64-test: no tools/app-tests/$(APP)-test.sh - is $(APP) an application tools/new-app.py made?)
endif
ifeq ($(filter $(APP),$(APP_PROGRAMS) $(C_APP_PROGRAMS)),)
$(error app64-test: $(APP) is in neither APP_PROGRAMS nor C_APP_PROGRAMS - the Makefile's new-app lines)
endif
ifneq ($(filter $(APP),$(C_APP_PROGRAMS)),)
ifneq ($(HAVE_CC),yes)
$(error app64-test: $(APP) is in C, and clang or ld.lld is not here (sudo apt install clang lld))
endif
endif
endif
.PHONY: app64-test
app64-test: iso64 cprogs64 tfstool-rs $(if $(filter $(APP),$(C_APP_PROGRAMS)),taajui64)
	$(call make-test-disk,$(APP64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),$(filter $(APP),$(APP_PROGRAMS)))
	$(if $(filter $(APP),$(C_APP_PROGRAMS)),$(call sign-disk-for,$(APP64_LOG).disk,$(APP)=$(C_BIN)/$(APP)))
	$(if $(filter $(APP),$(C_APP_PROGRAMS)),@$(TFSTOOL_RS) put $(APP64_LOG).disk bin/$(APP) $(C_BIN)/$(APP) > /dev/null)
	@TFSTOOL=$(TFSTOOL_RS) sh tools/app-tests/$(APP)-test.sh $(ISO64_IMG) $(APP64_LOG).disk $(APP64_LOG)
	@echo "app64-test passed: $(APP)"
# tools/new-app.py's host tests: on scratch copies, never this tree.
.PHONY: new-app-host-test
new-app-host-test:
	python3 -I tools/new-app-test.py

aarch64-edit-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@# 16 MiB, BOOT_TEST_DISK_BLOCKS: with greet (an application,
	@# APP_PROGRAMS) the 12 MiB disk had 141 blocks free beside term-3's
	@# and shell-6's programs, below TEST_DISK_MIN_FREE (toolkit-1's
	@# journal entry, bug 3).
	$(call make-test-disk-from,$(EDIT_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(BOOT_TEST_DISK_BLOCKS),greet)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/edit-test.sh aarch64 $(KERNEL_A64_IMAGE) $(EDIT_A64_LOG).disk $(EDIT_A64_LOG)
	@echo "aarch64-edit-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# Text in every language (K117): the terminal and the editor show
# Chinese, Japanese, Korean, nine Indian scripts, Hebrew, Arabic and Thai
# from the fonts in /fonts, and the screen is searched for each row as
# the same code draws it on the host (languages-test.sh). The fonts are
# 4.7 MB with the terminal's bold and oblique faces (term-14), 1208
# blocks with their licences. Since k234-k232-rest-1 the x86_64 boot
# also types a Japanese sentence through `ime kana` with the kana
# method's words (put-fonts.sh puts them: $(IPADIC_WORDS)).
LANGUAGES64_LOG     = $(BUILD_DIR)/languages64.log
LANGUAGES_A64_LOG   = $(BUILD_DIR)/aarch64/languages.log
# 16 MiB at first; 20 MiB since night-b3 (with the programs night-b3's
# branches made bigger, 16 MiB left the fonts no room: "put: no free
# blocks"); then 32 MiB, 8192 blocks (this comment stayed at 20); 40
# MiB since k234-k232-rest-1: the kana method's words (6.1 MiB). 48 MiB
# since stack-night-1: its base disk (139 signed programs) with the fonts
# and the words took 10363 blocks (tfstool fsck, 2026-12-26) - more than
# 10240, "put: no free blocks" - so 12288 leaves ~1900 (18%) for growth.
# 64 MiB since mak-hand-1: its programs alone grew by about 2 MiB
# (TEST_DISK_BLOCKS's note), past the ~1900 blocks left for growth.
LANGUAGES_DISK_BLOCKS = 16384

# The kana method's words (k234-k232-rest-1): made from IPAdic, the
# download pinned by its SHA-256 in tools/ipadic.sh (once into
# host-tools/ipadic), never kept in the repository. The same bytes every
# time; MKIMEWORDS_CLASSES (a tuning knob) is unset by the script.
$(IPADIC_WORDS): tools/ipadic.sh tools/mkimewords/src/main.rs tools/mkimewords/Cargo.toml tools/mkimewords/Cargo.lock imedict/src/lib.rs imedict/src/words.rs imedict/data/unihan.imedict imedict/data/LICENSE-ipadic fonts/disk/NotoSansCJK-Regular.ttf ttf/Cargo.toml $(wildcard ttf/src/*.rs)
	tools/ipadic.sh $@
.PHONY: ipadic-words
ipadic-words: $(IPADIC_WORDS)

# The system in another language (K307, i18n-1): German after
# `setting set language de`, the pseudo-locale with no string missed,
# English again (lang-test.sh says the steps). The locale package in use
# on its disk, as on the run disk.
LANG64_LOG = $(BUILD_DIR)/lang64.log
lang64-test: iso64 cprogs64 tfstool-rs locale-package64
	$(call make-test-disk,$(LANG64_LOG).disk)
	$(call put-locale-package,$(LANG64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/lang-test.sh x86_64 $(ISO64_IMG) $(LANG64_LOG).disk $(LANG64_LOG)
	@echo "lang64-test passed"

languages64-test: iso64 cprogs64 tfstool-rs $(IPADIC_WORDS)
	$(call make-test-disk,$(LANGUAGES64_LOG).disk,$(LANGUAGES_DISK_BLOCKS),ime)
	@TFSTOOL=$(TFSTOOL_RS) tools/put-fonts.sh $(LANGUAGES64_LOG).disk > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/languages-test.sh x86_64 $(ISO64_IMG) $(LANGUAGES64_LOG).disk $(LANGUAGES64_LOG)
	@echo "languages64-test passed"

aarch64-languages-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs $(if $(filter yes,$(HAVE_A64)),$(IPADIC_WORDS))
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(LANGUAGES_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(LANGUAGES_DISK_BLOCKS))
	@TFSTOOL=$(TFSTOOL_RS) tools/put-fonts.sh $(LANGUAGES_A64_LOG).disk > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/languages-test.sh aarch64 $(KERNEL_A64_IMAGE) $(LANGUAGES_A64_LOG).disk $(LANGUAGES_A64_LOG)
	@echo "aarch64-languages-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# TCC, the Tiny C Compiler (ports/tcc, journal entry 069): for each CPU
# a cross compiler that runs here, and the tcc that runs on TheTaaJ,
# compiled by clang and linked with that CPU's libc.a. tools/build-tcc.sh
# says what is built where; tools/put-tcc.sh puts it on a disk.
TCC_X86_DIR  = $(BUILD_DIR)/tcc/x86_64
TCC_A64_DIR  = $(BUILD_DIR)/tcc/aarch64
TCC64_LOG    = $(BUILD_DIR)/tcc64.log
TCC_A64_LOG  = $(BUILD_DIR)/aarch64/tcc.log

tcc64: libc64
ifeq ($(HAVE_CC),yes)
	@tools/build-tcc.sh x86_64 $(TCC_X86_DIR) $(LIBC_A) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)"
else
	@echo "Clang or lld not found: no tcc (sudo apt install clang lld)"
endif

tcc-aarch64: cprogs-aarch64
ifeq ($(HAVE_CC),yes)
	@tools/build-tcc.sh aarch64 $(TCC_A64_DIR) $(C_A64_BIN)/libc.a "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_LDFLAGS)"
else
	@echo "Clang or lld not found: no tcc for AArch64 (sudo apt install clang lld)"
endif

# NASM 3.01 (ports/nasm, J23): the assembler the BIOS loader is written
# for, as a program on TheTaaJ - nasm and ndisasm, compiled by clang for
# each CPU, linked with its libc.a and zlib (NASM's own copy is not
# taken). nasm-host builds the same sources for the host, which
# nasm64-test compares TheTaaJ's output with. tools/build-nasm.sh says
# how; ports/nasm/config/config.h is its configuration, by hand.
NASM_X86_DIR  = $(BUILD_DIR)/nasm/x86_64
NASM_A64_DIR  = $(BUILD_DIR)/nasm/aarch64
NASM_HOST_DIR = $(BUILD_DIR)/nasm/host
nasm64: libc64 zlib64
ifeq ($(HAVE_CC),yes)
	@AR=$(LLVM_AR) tools/build-nasm.sh x86_64 $(NASM_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)" $(LIBC_A) $(C_BIN)/libz.a
else
	@echo "Clang or lld not found: no nasm (sudo apt install clang lld)"
endif

nasm-aarch64: cprogs-aarch64 zlib-aarch64
ifeq ($(HAVE_CC),yes)
	@AR=$(LLVM_AR) tools/build-nasm.sh aarch64 $(NASM_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_LDFLAGS)" $(C_A64_BIN)/libc.a $(C_A64_BIN)/libz.a
else
	@echo "Clang or lld not found: no nasm for AArch64 (sudo apt install clang lld)"
endif

nasm-host:
	@AR=$(LLVM_AR) tools/build-nasm.sh host $(NASM_HOST_DIR)

# Git 2.56.1 (ports/git, K260): upstream git's C, built by its own
# Makefile for TheTaaJ - downloaded once into host-tools/, checked by its
# SHA-256 and changed by ports/git/git-taaj.patch (no fork: posix_spawn).
# tools/build-git.sh says how. git64-test makes a repository on TheTaaJ
# and the host's git checks it (kernel64/scripts/git-test.sh).
.PHONY: git64 git-aarch64 git64-test aarch64-git-test
GIT_X86_DIR   = $(BUILD_DIR)/git/x86_64
GIT_A64_DIR   = $(BUILD_DIR)/git/aarch64
GIT64_LOG     = $(BUILD_DIR)/git64.log
NETSURF64_LOG = $(BUILD_DIR)/netsurf64.log
GIT_A64_LOG   = $(BUILD_DIR)/aarch64/git.log
# NetSurf (netsurf64, below) is built the same way, beside git.
NETSURF_X86_DIR = $(BUILD_DIR)/netsurf/x86_64
git64: libc64 zlib64
ifeq ($(HAVE_CC),yes)
	+@AR=$(LLVM_AR) tools/build-git.sh x86_64 $(GIT_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)" $(LIBC_A) $(C_BIN)/libz.a
else
	@echo "Clang or lld not found: no git (sudo apt install clang lld)"
endif

git-aarch64: cprogs-aarch64 zlib-aarch64
ifeq ($(HAVE_CC),yes)
	+@AR=$(LLVM_AR) tools/build-git.sh aarch64 $(GIT_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_LDFLAGS)" $(C_A64_BIN)/libc.a $(C_A64_BIN)/libz.a
else
	@echo "Clang or lld not found: no git for AArch64 (sudo apt install clang lld)"
endif

git64-test: iso64 git64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/git-test.sh x86_64 $(ISO64_IMG) $(GIT64_LOG).disk $(GIT64_LOG) $(GIT_X86_DIR)/git
	@echo "git64-test passed"
else
	@echo "FAIL: git needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# NetSurf 3.11 (ports/netsurf, K235): the framebuffer browser and the
# libraries it is made of, built by their own Makefiles for TheTaaJ -
# downloaded once into host-tools/, checked by its SHA-256 and changed by
# ports/netsurf/netsurf-taaj.patch (TheTaaJ's surface "taaj", a fixed
# testament). One static program, $(NETSURF_X86_DIR)/netsurf, and the
# files it reads, $(NETSURF_X86_DIR)/res. tools/build-netsurf.sh says how.
.PHONY: netsurf64 netsurf64-test
netsurf64: libc64 zlib64
ifeq ($(HAVE_CC),yes)
	+@AR=$(LLVM_AR) tools/build-netsurf.sh x86_64 $(NETSURF_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)" $(LIBC_A) $(C_BIN)/libz.a
else
	@echo "Clang or lld not found: no NetSurf (sudo apt install clang lld)"
endif

# NetSurf draws a page from the disk in a boot, into memory, and the
# host checks the screen it wrote (kernel64/scripts/netsurf-test.sh).
# Its text is TheTaaJ's TrueType (k235-fonts-1: ports/netsurf/taaj-font.c
# over libc's taaj/font.h, the ttf crate's src/c.rs, host-tested by
# kernel64-test): the disk has /fonts, and the test checks that DejaVu
# Sans (regular, bold, oblique: k235-fonts-2's /fonts/sans), DejaVu Serif
# and the CJK font are read from it for the page's text, bold, italic,
# serif and Chinese, and that the heading is anti-aliased
# (netsurf-check.py). netsurf-window64-test and netsurf-web64-test have
# /fonts too, and check their text anti-aliased.
netsurf64-test: iso64 netsurf64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) SH=$(C_BIN)/sh $(KERNEL64_DIR)/scripts/netsurf-test.sh x86_64 $(ISO64_IMG) $(NETSURF64_LOG).disk $(NETSURF64_LOG) $(NETSURF_X86_DIR)/netsurf $(NETSURF_X86_DIR)/res
	@echo "netsurf64-test passed"
else
	@echo "FAIL: NetSurf needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# NetSurf in a window (k235-window-1, K235 step 2): the "taaj" surface
# draws in a TheTaaJ window (libc's taaj/window.h) unless NSFB_TAAJ_DUMP
# or NSFB_TAAJ_HEADLESS is set (netsurf64-test sets the first, so it
# stays headless). netsurf-input-test checks on the host how the
# window's events become libnsfb's (ports/netsurf/taaj-input.h: the key
# table, the buttons, the wheel, a resize, the close box), compiled with
# the host's cc against libnsfb_event.h from the tree netsurf64 unpacks
# and libc's taaj/window.h (-idirafter: the host's own headers first).
# netsurf-window64-test boots to it: a page shown in a window on the
# desktop, scrolled by a key, resized and closed by the window manager's
# keys, its pixels checked on QEMU's screen
# (kernel64/scripts/netsurf-window-test.sh, netsurf-window-check.py).
NETSURF_WINDOW64_LOG = $(BUILD_DIR)/netsurf-window64.log
.PHONY: netsurf-input-test netsurf-window64-test
netsurf-input-test: netsurf64
	@$(HOST_CC) -std=c11 -O2 -Wall -Wextra -Werror -I $(NETSURF_X86_DIR)/netsurf-all-3.11/libnsfb/include \
	    -idirafter $(LIBC_DIR)/include ports/netsurf/taaj-input-test.c -o $(BUILD_DIR)/netsurf-input-test
	@$(BUILD_DIR)/netsurf-input-test
	@echo "netsurf-input-test passed"

netsurf-window64-test: iso64 netsurf64 netsurf-input-test tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/netsurf-window-test.sh $(ISO64_IMG) $(NETSURF_WINDOW64_LOG).disk $(NETSURF_WINDOW64_LOG) $(NETSURF_X86_DIR)/netsurf $(NETSURF_X86_DIR)/res
	@echo "netsurf-window64-test passed"
else
	@echo "FAIL: NetSurf needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# NetSurf on the web (k235-web-1, K235 step 3): http: and https: fetched
# over TheTaaJ's own TCP and TLS 1.3 (ports/netsurf/taaj-fetch.c, over
# libc's taaj/tls.h and taaj/http.h), PNG and JPEG drawn by the image
# crate (taaj-image.c, over taaj/image.h). netsurf-web64-test boots to
# it: a page with a PNG and a JPEG from a server on this host, over http
# and over https with a test CA the test makes and puts only on its own
# disk; their pixels checked on QEMU's screen; two bad pictures refused;
# and a certificate for another name refused, NetSurf's error page shown
# (kernel64/scripts/netsurf-web-test.sh, netsurf-web-host.py,
# netsurf-web-check.py). The shims' own tests are host tests: tls's
# tests/c.rs, image's and http's src/c.rs (kernel64-test runs them).
NETSURF_WEB64_LOG = $(BUILD_DIR)/netsurf-web64.log
.PHONY: netsurf-web64-test
netsurf-web64-test: iso64 netsurf64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/netsurf-web-test.sh $(ISO64_IMG) $(NETSURF_WEB64_LOG).disk $(NETSURF_WEB64_LOG) $(NETSURF_X86_DIR)/netsurf $(NETSURF_X86_DIR)/res
	@echo "netsurf-web64-test passed"
else
	@echo "FAIL: NetSurf needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# sc 7.16_1.2.0 (ports/sc, K236's office part, office-1): the spreadsheet
# calculator, a terminal program, and psc, which makes a table of words
# and numbers (a CSV) into its file; drawn by PDCursesMod 4.5.4's VT
# port (ports/pdcurses), the curses TheTaaJ has. Both downloaded once
# into host-tools/, checked by their SHA-256 and changed by their ports'
# patches; built by tools/build-sc.sh (their own builds want a host to
# configure on). sc-host builds the same for this machine: sc64-test
# compares what TheTaaJ's sc saved with what the host's reads from it.
# sc and psc go on the run disk (with the tutorial in /share/sc) only if
# built (make sc64), as NetSurf and Mesa.
.PHONY: sc64 sc-aarch64 sc-host sc64-test
SC_X86_DIR  = $(BUILD_DIR)/sc/x86_64
SC_A64_DIR  = $(BUILD_DIR)/sc/aarch64
SC_HOST_DIR = $(BUILD_DIR)/sc/host
SC64_LOG    = $(BUILD_DIR)/sc64.log
sc64: libc64
ifeq ($(HAVE_CC),yes)
	@tools/build-sc.sh x86_64 $(SC_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)" $(LIBC_A)
else
	@echo "Clang or lld not found: no sc (sudo apt install clang lld)"
endif

sc-aarch64: cprogs-aarch64
ifeq ($(HAVE_CC),yes)
	@tools/build-sc.sh aarch64 $(SC_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_LDFLAGS)" $(C_A64_BIN)/libc.a
else
	@echo "Clang or lld not found: no sc for AArch64 (sudo apt install clang lld)"
endif

sc-host:
	@tools/build-sc.sh host $(SC_HOST_DIR)

# PDCursesMod's key reader (ports/pdcurses/keys-test.py, office-wg-1's
# review): overlong and unknown control sequences, a Ctrl+Shift burst,
# malformed mouse reports and broken UTF-8, sent to the host's sc (the
# narrow build, asserts on); sc must keep going and save what follows.
.PHONY: sc-keys-test
sc-keys-test: sc-host
	@python3 -I ports/pdcurses/keys-test.py $(CURDIR)/$(SC_HOST_DIR)/sc $(BUILD_DIR)/pdcurses-keys

# sc in a boot (ports/sc/sc-test.sh): a spreadsheet opened in the
# terminal, a formula typed and a cell changed through PDCurses' screen
# and keys, saved, quit and opened again; a CSV made into a sheet by
# psc; and the saved file, read back off the disk, shows the host's sc
# the same total. Not in test64 by default (TEST64_SC below): run where
# sc is built already, as Mesa's boots.
sc64-test: iso64 sc64 sc-host tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) ports/sc/sc-test.sh $(ISO64_IMG) $(SC64_LOG).disk $(SC64_LOG) $(SC_X86_DIR)/sc $(SC_X86_DIR)/psc $(SC_HOST_DIR)/sc
	@echo "sc64-test passed"
else
	@echo "FAIL: sc needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# WordGrinder 0.8 (ports/wordgrinder, K236's office part, office-wg-1):
# a word processor for the terminal - styled paragraphs and words, its
# own .wg file, HTML, Markdown, OpenDocument (.odt), LaTeX, troff, RTF
# and text exported, HTML, Markdown, .odt and text imported. Its Lua 5.1
# program and libraries are built in; zlib is ports/zlib's; drawn by
# PDCursesMod built wide and UTF-8 (beside sc's narrow build). Built by
# tools/build-wordgrinder.sh; wordgrinder-host builds the same for this
# machine, and wordgrinder-host-test runs WordGrinder's own 65 tests on
# it. On the run disk only if built (make wordgrinder64), as sc.
.PHONY: wordgrinder64 wordgrinder-aarch64 wordgrinder-host wordgrinder-host-test wordgrinder64-test
WG_X86_DIR  = $(BUILD_DIR)/wordgrinder/x86_64
WG_A64_DIR  = $(BUILD_DIR)/wordgrinder/aarch64
WG_HOST_DIR = $(BUILD_DIR)/wordgrinder/host
WG64_LOG    = $(BUILD_DIR)/wordgrinder64.log
wordgrinder64: libc64 zlib64
ifeq ($(HAVE_CC),yes)
	@tools/build-wordgrinder.sh x86_64 $(WG_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)" $(LIBC_A) $(C_BIN)/libz.a
else
	@echo "Clang or lld not found: no WordGrinder (sudo apt install clang lld)"
endif

wordgrinder-aarch64: cprogs-aarch64 zlib-aarch64
ifeq ($(HAVE_CC),yes)
	@tools/build-wordgrinder.sh aarch64 $(WG_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_LDFLAGS)" $(C_A64_BIN)/libc.a $(C_A64_BIN)/libz.a
else
	@echo "Clang or lld not found: no WordGrinder for AArch64 (sudo apt install clang lld)"
endif

wordgrinder-host:
	@tools/build-wordgrinder.sh host $(WG_HOST_DIR)

# WordGrinder's own test suite (its tests/, build.lua's list), each run
# as upstream's build runs it: `wordgrinder --lua TEST` in its tree; and
# its terminal side through a pty with the keys TheTaaJ's terminal
# sends (ports/wordgrinder/wg-pty-test.py: what patches/01 and 02 fix).
wordgrinder-host-test: wordgrinder-host sc-keys-test
	@ports/wordgrinder/wg-suite.sh $(CURDIR)/$(WG_HOST_DIR)/wordgrinder $(WG_HOST_DIR)/wg-src $(BUILD_DIR)/wordgrinder-suite
	@python3 -I ports/wordgrinder/wg-pty-test.py $(CURDIR)/$(WG_HOST_DIR)/wordgrinder ports/wordgrinder/letter.txt $(BUILD_DIR)/wordgrinder-pty

# WordGrinder in a boot (ports/wordgrinder/wg-test.sh): a text file
# made into a document, the document opened in the terminal, a paragraph
# with a bold word typed, saved, quit; the saved document exported as
# HTML, Markdown and .odt from the command line and the .odt imported
# again; the files read back off the disk and checked on the host, the
# .wg file by the host's WordGrinder too.
wordgrinder64-test: iso64 wordgrinder64 wordgrinder-host tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) ports/wordgrinder/wg-test.sh $(ISO64_IMG) $(WG64_LOG).disk $(WG64_LOG) $(WG_X86_DIR)/wordgrinder $(WG_HOST_DIR)/wordgrinder
	@echo "wordgrinder64-test passed"
else
	@echo "FAIL: WordGrinder needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# docread (ports/docread, K236's office part, office-docread-1): .odt and
# .docx documents as Markdown or plain text, a library (libdocread.a)
# and a program over it, on expat 2.11.0 (ports/expat) and zlib 1.3.2's
# minizip (ports/minizip), both downloaded and checked by
# tools/build-docread.sh. Every size it reads is bounded (docread.h).
# docread-host is the same build for this machine with AddressSanitizer
# and UndefinedBehaviorSanitizer, which docread-host-test runs: the
# sample (ports/docread/docs.py) both ways, every limit crossed, hostile
# archives and XML refused; with WordGrinder's host build, an .odt it
# wrote is read too. On the run disk only if built (make docread64).
.PHONY: docread64 docread-aarch64 docread-host docread-host-test docread64-test docread-fuzz
DOCREAD_X86_DIR  = $(BUILD_DIR)/docread/x86_64
DOCREAD_A64_DIR  = $(BUILD_DIR)/docread/aarch64
DOCREAD_HOST_DIR = $(BUILD_DIR)/docread/host
DOCREAD64_LOG    = $(BUILD_DIR)/docread64.log
docread64: libc64 zlib64
ifeq ($(HAVE_CC),yes)
	@tools/build-docread.sh x86_64 $(DOCREAD_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)" $(LIBC_A) $(C_BIN)/libz.a
else
	@echo "Clang or lld not found: no docread (sudo apt install clang lld)"
endif

docread-aarch64: cprogs-aarch64 zlib-aarch64
ifeq ($(HAVE_CC),yes)
	@tools/build-docread.sh aarch64 $(DOCREAD_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_LDFLAGS)" $(C_A64_BIN)/libc.a $(C_A64_BIN)/libz.a
else
	@echo "Clang or lld not found: no docread for AArch64 (sudo apt install clang lld)"
endif

docread-host:
	@tools/build-docread.sh host $(DOCREAD_HOST_DIR)

docread-host-test: docread-host
	@python3 -I ports/docread/test-docread.py $(CURDIR)/$(DOCREAD_HOST_DIR)/docread $(BUILD_DIR)/docread-test \
	    $(if $(wildcard $(WG_HOST_DIR)/wordgrinder),$(CURDIR)/$(WG_HOST_DIR)/wordgrinder)

# docread in a boot (ports/docread/docread-test.sh): the sample as .odt
# and .docx converted on TheTaaJ, each to Markdown and to text, the
# output written by the shell's redirection and compared on the host
# with what docs.py says, byte for byte; a hostile archive refused.
docread64-test: iso64 docread64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) ports/docread/docread-test.sh $(ISO64_IMG) $(DOCREAD64_LOG).disk $(DOCREAD64_LOG) $(DOCREAD_X86_DIR)/docread
	@echo "docread64-test passed"
else
	@echo "FAIL: docread needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# docread fuzzed on the host: ports/docread/docread-fuzz.c with the
# host's clang, libFuzzer, AddressSanitizer and UBSan, for
# DOCREAD_FUZZ_SECONDS, from docs.py's sample documents and their XML
# parts (the target's first byte chooses a part, put in a zip it makes,
# so mutations reach the XML handlers); what it found
# interesting is kept in build/fuzz/corpus/docread, a crash written to
# build/fuzz/crashes/docread/ (as vplay-fuzz).
DOCREAD_FUZZ_SECONDS ?= 60
docread-fuzz:
	@tools/build-docread.sh fuzz $(BUILD_DIR)/docread/fuzz
	@mkdir -p $(BUILD_DIR)/fuzz/corpus/docread $(BUILD_DIR)/fuzz/crashes/docread
	@python3 -I ports/docread/docs.py --seeds $(BUILD_DIR)/fuzz/corpus/docread
	@$(BUILD_DIR)/docread/fuzz/docread-fuzz -max_total_time=$(DOCREAD_FUZZ_SECONDS) -rss_limit_mb=2048 -timeout=20 -print_final_stats=1 \
	    -artifact_prefix=$(BUILD_DIR)/fuzz/crashes/docread/ $(BUILD_DIR)/fuzz/corpus/docread 2>&1 | grep -E 'Done|stat::number_of_executed_units|ERROR|SUMMARY|crash-|timeout-|leak-' ; \
	    if ls $(BUILD_DIR)/fuzz/crashes/docread/ | grep -q .; then echo "docread-fuzz: a crash (build/fuzz/crashes/docread/)"; exit 1; fi
	@echo "docread-fuzz: no crash in $(DOCREAD_FUZZ_SECONDS) s"

# H.264 and VP9 films (K236, k236-video-1): FFmpeg 9.1's own decoders
# and its MP4 and Matroska/WebM demuxers, LGPL only and nothing else of
# it (ports/ffmpeg/UPSTREAM), and vplay, the player made of them, which
# shows a film in a window or, with -c, prints each frame's MD5 and how
# fast they were decoded. tools/build-ffmpeg.sh says how; the source is
# downloaded once into host-tools/. vplay-test checks on the host what
# vplay decides itself (ports/ffmpeg/vplay.h: the window's size, YUV to
# RGB, drawing, timing).
.PHONY: vplay64 vplay-aarch64 vplay-test video-codecs64-test aarch64-video-codecs-test
VPLAY_X86_DIR = $(BUILD_DIR)/ffmpeg/x86_64
VPLAY_A64_DIR = $(BUILD_DIR)/ffmpeg/aarch64
vplay64: libc64
ifeq ($(HAVE_CC),yes)
	+@AR=$(LLVM_AR) tools/build-ffmpeg.sh x86_64 $(VPLAY_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)" $(LIBC_A)
else
	@echo "Clang or lld not found: no vplay (sudo apt install clang lld)"
endif

vplay-aarch64: cprogs-aarch64
ifeq ($(HAVE_CC),yes)
	+@AR=$(LLVM_AR) tools/build-ffmpeg.sh aarch64 $(VPLAY_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_LDFLAGS)" $(C_A64_BIN)/libc.a
else
	@echo "Clang or lld not found: no vplay for AArch64 (sudo apt install clang lld)"
endif

# vplay on the run disks (k236-video-3): `make run64`'s disk, the stick
# (RUN_DISK_BOOT=yes, so what `install` copies) and run-aarch64's carry
# vplay wherever FFmpeg builds - clang and lld here, and its source in
# host-tools/ or a network to fetch it (the first build about 3 minutes,
# then only vplay.c's link). `VPLAY=no` leaves it out. A build that
# fails (no network, say) does not stop the disk: vplay is left out with
# a line saying so, and `video` - the small Rust player of Motion JPEG
# AVI films on every disk - stays the player there. vplay goes in /bin,
# signed, so the shell gives it its manifest's names (windows, audio,
# the files to read).
# (VPLAY ?= yes is set above run-disk, whose prerequisites read it.)
.PHONY: vplay64-for-disk vplay-aarch64-for-disk
vplay64-for-disk: libc64
ifeq ($(HAVE_CC),yes)
	+@AR=$(LLVM_AR) tools/build-ffmpeg.sh x86_64 $(VPLAY_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)" $(LIBC_A) \
	    || { rm -f $(VPLAY_X86_DIR)/vplay; echo "run disk: vplay did not build (above): left out; video still plays AVI films"; }
endif
vplay-aarch64-for-disk: cprogs-aarch64
ifeq ($(HAVE_CC),yes)
	+@AR=$(LLVM_AR) tools/build-ffmpeg.sh aarch64 $(VPLAY_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_LDFLAGS)" $(C_A64_BIN)/libc.a \
	    || { rm -f $(VPLAY_A64_DIR)/vplay; echo "run disk: vplay for AArch64 did not build (above): left out; video still plays AVI films"; }
endif
# put-vplay DISK VPLAY: VPLAY in DISK's /bin, signed, if it was built
# (and VPLAY is not no); else an old one taken off the kept disk, so
# that /bin/vplay is never a program from an earlier build.
define put-vplay
	@if [ "$(filter 1 yes,$(VPLAY))" ] && [ -f $(2) ]; then \
	    $(call put-signed-program,$(1),vplay,$(2)) || exit 1; \
	else $(TFSTOOL_RS) rm $(1) bin/vplay > /dev/null 2>&1; \
	    echo "$(1): no vplay ($(if $(filter 1 yes,$(VPLAY)),not built,VPLAY=$(VPLAY))): video plays AVI films"; fi
endef

vplay-test:
	@mkdir -p $(BUILD_DIR)
	@$(HOST_CC) -std=c11 -O2 -Wall -Wextra -Werror ports/ffmpeg/vplay-test.c -o $(BUILD_DIR)/vplay-test
	@$(BUILD_DIR)/vplay-test

# vplay.h fuzzed on the host (k236-video-2): ports/ffmpeg/vplay-fuzz.c
# with the host's clang, libFuzzer and AddressSanitizer, for
# VPLAY_FUZZ_SECONDS; what it found interesting is kept in
# build/fuzz/corpus/vplay, a crash written to build/fuzz/crashes/vplay/.
# (fuzz/'s targets are Rust, tools/fuzz.sh's; FFmpeg's own parsers are
# fuzzed upstream, OSS-Fuzz.)
# The host's own clang (the project's LLVM on PATH has no libFuzzer).
VPLAY_FUZZ_SECONDS ?= 60
VPLAY_FUZZ_CC ?= /usr/bin/clang
.PHONY: vplay-fuzz
vplay-fuzz:
	@mkdir -p $(BUILD_DIR)/fuzz/corpus/vplay $(BUILD_DIR)/fuzz/crashes/vplay
	@$(VPLAY_FUZZ_CC) -std=c11 -O1 -g -Wall -Wextra -Werror -fsanitize=fuzzer,address,undefined -fno-sanitize-recover=undefined \
	    ports/ffmpeg/vplay-fuzz.c -o $(BUILD_DIR)/vplay-fuzz
	@$(BUILD_DIR)/vplay-fuzz -max_total_time=$(VPLAY_FUZZ_SECONDS) -print_final_stats=1 \
	    -artifact_prefix=$(BUILD_DIR)/fuzz/crashes/vplay/ $(BUILD_DIR)/fuzz/corpus/vplay 2>&1 | grep -E 'Done|stat::number_of_executed_units|ERROR|SUMMARY|crash-' ; \
	    if ls $(BUILD_DIR)/fuzz/crashes/vplay/ | grep -q .; then echo "vplay-fuzz: a crash (build/fuzz/crashes/vplay/)"; exit 1; fi
	@echo "vplay-fuzz: no crash in $(VPLAY_FUZZ_SECONDS) s"

# The run disk's vplay (k236-video-3): a run disk made by run-disk as
# for a user (at another path, so the user's own is not touched) must
# carry vplay, signed, and play a film from it with its sound
# (kernel64/scripts/vplay-run-test.sh; the film made by the host's
# FFmpeg, as video-codecs64-test's).
VPLAY_RUN64_LOG = $(BUILD_DIR)/vplay-run64.log
.PHONY: vplay-run64-test
vplay-run64-test: iso64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@rm -f $(VPLAY_RUN64_LOG).disk $(VPLAY_RUN64_LOG).disk.tosign
	+@$(MAKE) --no-print-directory run-disk RUN_DISK=$(VPLAY_RUN64_LOG).disk VPLAY=yes RUN_DISK_BOOT=no > $(VPLAY_RUN64_LOG).make 2>&1 \
	    || { tail -20 $(VPLAY_RUN64_LOG).make; echo "FAIL: the run disk was not made (all of it: $(VPLAY_RUN64_LOG).make)"; exit 1; }
	@grep -a 'vplay' $(VPLAY_RUN64_LOG).make || true
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/vplay-run-test.sh $(ISO64_IMG) $(VPLAY_RUN64_LOG).disk $(VPLAY_RUN64_LOG)
	@echo "vplay-run64-test passed"
else
	@echo "FAIL: vplay needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# The films are made at test time by the host's FFmpeg with x264 and
# libvpx (tools/host-ffmpeg.sh builds one into host-tools/ unless
# FFMPEG names one), from its testsrc2 pattern - never committed. The
# boot decodes each with `vplay -c`, and every frame's MD5 must be the
# host's FFmpeg's (and, for VP9, libvpx's); the speed at 640x360 is
# printed beside the host's. Then one film plays in a window
# (kernel64/scripts/video-codecs-test.sh).
VIDEO_CODECS64_LOG = $(BUILD_DIR)/video-codecs64.log
VIDEO_CODECS_A64_LOG = $(BUILD_DIR)/aarch64/video-codecs.log
video-codecs64-test: iso64 vplay64 vplay-test tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/video-codecs-test.sh x86_64 $(ISO64_IMG) $(VIDEO_CODECS64_LOG).disk $(VIDEO_CODECS64_LOG) $(VPLAY_X86_DIR)/vplay
	@echo "video-codecs64-test passed"
else
	@echo "FAIL: vplay needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-video-codecs-test: kernel-aarch64 vplay-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/video-codecs-test.sh aarch64 $(KERNEL_A64_IMAGE) $(VIDEO_CODECS_A64_LOG).disk $(VIDEO_CODECS_A64_LOG) $(VPLAY_A64_DIR)/vplay
	@echo "aarch64-video-codecs-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 vplay boot is not run"
endif

# mail64-test (K236): `mail` lists and reads an INBOX over IMAP and sends
# over SMTP, both TLS from the first byte, to the host's mail-host.py;
# the message sent comes back and is read again (scripts/mail-test.sh).
.PHONY: mail64-test
MAIL64_LOG = $(BUILD_DIR)/mail64.log
mail64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(MAIL64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/mail-test.sh $(ISO64_IMG) $(MAIL64_LOG).disk $(MAIL64_LOG)
	@echo "mail64-test passed"

# githttp64-test (K260): git on TheTaaJ clones, pushes and fetches over
# HTTP and HTTPS through git-remote-http, TheTaaJ's own remote helper
# (user/src/bin/common/git_remote.rs, the gitwire crate), from the
# host's `git http-backend` (kernel64/scripts/git-http-test.sh); since
# k261-rest-1 it also refuses a certificate for another name, one from a
# CA http.sslCAInfo does not name, and http.sslVerify false, and trusts
# http.sslCAInfo's file alone. git-trust-host-test: what the helper
# trusts, decided and read on the host (user/src/bin/common/git_trust.rs).
.PHONY: githttp64-test git-trust-host-test
git-trust-host-test:
	@mkdir -p $(BUILD_DIR)
	@rustc --edition 2021 --test user/src/bin/common/git_trust.rs -o $(BUILD_DIR)/git-trust-host-test
	@$(BUILD_DIR)/git-trust-host-test -q
	@echo "git-trust-host-test passed"
GITHTTP64_LOG = $(BUILD_DIR)/githttp64.log
githttp64-test: iso64 git64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/git-http-test.sh $(ISO64_IMG) $(GITHTTP64_LOG).disk $(GITHTTP64_LOG) $(GIT_X86_DIR)/git $(USER_BIN) $(C_BIN)/sh
	@echo "githttp64-test passed"
else
	@echo "FAIL: git needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# git over SSH, both ways (K260 with K185, git-ssh-1): TheTaaJ's git and
# ssh clone, push and fetch at an OpenSSH sshd on this host; this host's
# git pushes, clones, lists and archives at TheTaaJ's sshd, which runs
# TheTaaJ's git (kernel64/scripts/git-ssh-test.sh).
.PHONY: git-ssh64-test aarch64-git-ssh-test
GITSSH64_LOG  = $(BUILD_DIR)/gitssh64.log
GITSSH_A64_LOG = $(BUILD_DIR)/aarch64/gitssh.log
git-ssh64-test: iso64 git64 user64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/git-ssh-test.sh x86_64 $(ISO64_IMG) $(GITSSH64_LOG).disk $(GITSSH64_LOG) $(GIT_X86_DIR)/git $(USER_BIN) $(C_BIN)/sh
	@echo "git-ssh64-test passed"
else
	@echo "FAIL: git needs clang and lld (sudo apt install clang lld)"; exit 1
endif
aarch64-git-ssh-test: kernel-aarch64 git-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/git-ssh-test.sh aarch64 $(KERNEL_A64_IMAGE) $(GITSSH_A64_LOG).disk $(GITSSH_A64_LOG) $(GIT_A64_DIR)/git $(A64_USER_BIN) $(C_A64_BIN)/sh
	@echo "aarch64-git-ssh-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 git-ssh boot is not run"
endif

aarch64-git-test: kernel-aarch64 git-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/git-test.sh aarch64 $(KERNEL_A64_IMAGE) $(GIT_A64_LOG).disk $(GIT_A64_LOG) $(GIT_A64_DIR)/git
	@echo "aarch64-git-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 git boot is not run"
endif

# CPython 3.14.4 (ports/python, K264): upstream Python, built by its own
# configure and Makefile for TheTaaJ - downloaded once into host-tools/,
# checked by its SHA-256 and changed by ports/python/python-taaj.patch;
# every module built into the one program (no shared libraries yet).
# tools/build-python.sh says how; it needs Python 3.14 on the host.
# python64-test runs Python on TheTaaJ (kernel64/scripts/python-test.sh).
.PHONY: python64 python-aarch64 python64-test aarch64-python-test
PYTHON_X86_DIR = $(BUILD_DIR)/python/x86_64
PYTHON_A64_DIR = $(BUILD_DIR)/python/aarch64
PYTHON64_LOG   = $(BUILD_DIR)/python64.log
PYTHON_A64_LOG = $(BUILD_DIR)/aarch64/python.log
python64: libc64 zlib64
ifeq ($(HAVE_CC),yes)
	+@AR=$(LLVM_AR) tools/build-python.sh x86_64 $(PYTHON_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_LDFLAGS)" $(LIBC_A) $(C_BIN)/libz.a
else
	@echo "Clang or lld not found: no Python (sudo apt install clang lld)"
endif

python-aarch64: cprogs-aarch64 zlib-aarch64
ifeq ($(HAVE_CC),yes)
	+@AR=$(LLVM_AR) tools/build-python.sh aarch64 $(PYTHON_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_LDFLAGS)" $(C_A64_BIN)/libc.a $(C_A64_BIN)/libz.a
else
	@echo "Clang or lld not found: no Python for AArch64 (sudo apt install clang lld)"
endif

python64-test: iso64 python64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) SH=$(C_BIN)/sh $(KERNEL64_DIR)/scripts/python-test.sh x86_64 $(ISO64_IMG) $(PYTHON64_LOG).disk $(PYTHON64_LOG) $(PYTHON_X86_DIR)/root
	@echo "python64-test passed"
else
	@echo "FAIL: Python needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-python-test: kernel-aarch64 python-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) SH=$(C_A64_BIN)/sh $(KERNEL64_DIR)/scripts/python-test.sh aarch64 $(KERNEL_A64_IMAGE) $(PYTHON_A64_LOG).disk $(PYTHON_A64_LOG) $(PYTHON_A64_DIR)/root
	@echo "aarch64-python-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 Python boot is not run"
endif

# TheTaaJ's own Python tools (tools/*.py that need no git, cargo or
# QEMU) run on TheTaaJ, each one's output, exit code and files the
# host's (kernel64/scripts/python-tools-test.sh, k264-1).
.PHONY: python64-tools-test aarch64-python-tools-test
PYTHON_TOOLS64_LOG   = $(BUILD_DIR)/python-tools64.log
PYTHON_TOOLS_A64_LOG = $(BUILD_DIR)/aarch64/python-tools.log
python64-tools-test: iso64 python64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) SH=$(C_BIN)/sh $(KERNEL64_DIR)/scripts/python-tools-test.sh x86_64 $(ISO64_IMG) $(PYTHON_TOOLS64_LOG).disk $(PYTHON_TOOLS64_LOG) $(PYTHON_X86_DIR)/root
	@echo "python64-tools-test passed"
else
	@echo "FAIL: Python needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-python-tools-test: kernel-aarch64 python-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) SH=$(C_A64_BIN)/sh $(KERNEL64_DIR)/scripts/python-tools-test.sh aarch64 $(KERNEL_A64_IMAGE) $(PYTHON_TOOLS_A64_LOG).disk $(PYTHON_TOOLS_A64_LOG) $(PYTHON_A64_DIR)/root
	@echo "aarch64-python-tools-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 Python tools boot is not run"
endif

# CPython's own tests on TheTaaJ, some modules of them: not pass or fail,
# but what unittest counted for each (kernel64/scripts/python-suite.sh,
# k264-1); each module's output in LOG.work/out. PYTHON_SUITE names the
# modules, PYTHON_SUITE_WAITS the 90-second waits the boot may take.
.PHONY: python64-suite aarch64-python-suite
PYTHON_SUITE ?= test_json test_re test_tempfile test_os
PYTHON_SUITE_WAITS ?= 6
# Test cases left out of every module (regrtest's -i, k264-2): a
# test that hangs here would take its module's whole time limit.
PYTHON_SUITE_IGNORE ?=
# Each module's time limit, seconds (k264-4).
PYTHON_SUITE_LIMIT ?= 420
PYTHON_SUITE64_LOG   = $(BUILD_DIR)/python-suite64.log
PYTHON_SUITE_A64_LOG = $(BUILD_DIR)/aarch64/python-suite.log
python64-suite: iso64 python64 cprogs64 tfstool-rs
	@WAITS=$(PYTHON_SUITE_WAITS) LIMIT=$(PYTHON_SUITE_LIMIT) IGNORE='$(PYTHON_SUITE_IGNORE)' TFSTOOL=$(TFSTOOL_RS) SH=$(C_BIN)/sh $(KERNEL64_DIR)/scripts/python-suite.sh x86_64 $(ISO64_IMG) $(PYTHON_SUITE64_LOG).disk $(PYTHON_SUITE64_LOG) $(PYTHON_X86_DIR)/root $(PYTHON_SUITE)

aarch64-python-suite: kernel-aarch64 python-aarch64 tfstool-rs
	@mkdir -p $(BUILD_DIR)/aarch64
	@WAITS=$(PYTHON_SUITE_WAITS) LIMIT=$(PYTHON_SUITE_LIMIT) IGNORE='$(PYTHON_SUITE_IGNORE)' TFSTOOL=$(TFSTOOL_RS) SH=$(C_A64_BIN)/sh $(KERNEL64_DIR)/scripts/python-suite.sh aarch64 $(KERNEL_A64_IMAGE) $(PYTHON_SUITE_A64_LOG).disk $(PYTHON_SUITE_A64_LOG) $(PYTHON_A64_DIR)/root $(PYTHON_SUITE)

# tcc on TheTaaJ compiles three programs there, which run there; then
# the C library and every C program, by a script (libc/build.taaj);
# then a program typed into the editor. What it wrote is compared, byte
# for byte, with what the cross compiler writes from the same sources.
tcc64-test: iso64 user64 tcc64 zlib64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) EDIT=$(USER_BIN)/edit LIBZ_A=$(C_BIN)/libz.a $(KERNEL64_DIR)/scripts/tcc-test.sh x86_64 $(ISO64_IMG) $(TCC64_LOG).disk $(TCC64_LOG) $(TCC_X86_DIR) $(LIBC_A)
	@echo "tcc64-test passed"
else
	@echo "FAIL: tcc needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# Ninja 1.12.1 (ports/ninja, K263): the build system CMake and Meson
# write for, upstream's C++ as it is, built with the C++ port (entry
# 072) - TheTaaJ is POSIX enough that only its file list is ours. It
# starts each command through /bin/sh with posix_spawn, as on Linux, and
# waits with ppoll. ninja64-test builds a program with tcc on TheTaaJ.
.PHONY: ninja64 ninja-aarch64 ninja64-test aarch64-ninja-test
NINJA_PARTS = build build_log clean clparser debug_flags deps_log disk_interface dyndep dyndep_parser \
              edit_distance eval_env graph graphviz json line_printer manifest_parser metrics missing_deps \
              parser state status string_piece_util util version depfile_parser lexer subprocess-posix ninja
# Upstream's flags for a POSIX system with ppoll; its warnings are its own
# (no -Werror: one function only Windows calls is unused here).
NINJA_FLAGS = -DUSE_PPOLL -DNINJA_PYTHON=\"python3\" -Wno-unused-function
NINJA_X86_DIR = $(BUILD_DIR)/ninja/x86_64
NINJA_A64_DIR = $(BUILD_DIR)/ninja/aarch64
NINJA64_LOG   = $(BUILD_DIR)/ninja64.log
NINJA_A64_LOG = $(BUILD_DIR)/aarch64/ninja.log
ninja64: cxx64
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(NINJA_X86_DIR)
	$(file >$(BUILD_DIR)/ninja-x86_64.flags.new,$(TAAJ_CXXFLAGS) $(NINJA_FLAGS))
	@$(call objects-follow-flags,$(BUILD_DIR)/ninja-x86_64.flags,$(NINJA_X86_DIR)/*.o)
	@for part in $(NINJA_PARTS); do \
	    [ $(NINJA_X86_DIR)/$$part.o -nt ports/ninja/$$part.cc ] && [ $(NINJA_X86_DIR)/$$part.o -nt $(CXX_X86_DIR)/libc++.a ] && continue; \
	    echo "  CXX     ports/ninja/$$part.cc"; \
	    clang $(subst -Werror,,$(subst -Wextra,,$(TAAJ_CXXFLAGS))) $(NINJA_FLAGS) -c ports/ninja/$$part.cc -o $(NINJA_X86_DIR)/$$part.o || exit 1; \
	done
	@ld.lld $(TAAJ_CXX_LDFLAGS) $(addprefix $(NINJA_X86_DIR)/,$(addsuffix .o,$(NINJA_PARTS))) $(CXX_X86_DIR)/libc++.a $(LIBC_A) -o $(NINJA_X86_DIR)/ninja
else
	@echo "Clang or lld not found: no ninja (sudo apt install clang lld)"
endif

ninja-aarch64: cxx-aarch64
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(NINJA_A64_DIR)
	$(file >$(BUILD_DIR)/ninja-aarch64.flags.new,$(TAAJ_A64_CXXFLAGS) $(NINJA_FLAGS))
	@$(call objects-follow-flags,$(BUILD_DIR)/ninja-aarch64.flags,$(NINJA_A64_DIR)/*.o)
	@for part in $(NINJA_PARTS); do \
	    [ $(NINJA_A64_DIR)/$$part.o -nt ports/ninja/$$part.cc ] && [ $(NINJA_A64_DIR)/$$part.o -nt $(CXX_A64_DIR)/libc++.a ] && continue; \
	    echo "  CXX     ports/ninja/$$part.cc (AArch64)"; \
	    clang $(subst -Werror,,$(subst -Wextra,,$(TAAJ_A64_CXXFLAGS))) $(NINJA_FLAGS) -c ports/ninja/$$part.cc -o $(NINJA_A64_DIR)/$$part.o || exit 1; \
	done
	@ld.lld $(TAAJ_A64_CXX_LDFLAGS) $(addprefix $(NINJA_A64_DIR)/,$(addsuffix .o,$(NINJA_PARTS))) $(CXX_A64_DIR)/libc++.a $(C_A64_BIN)/libc.a -o $(NINJA_A64_DIR)/ninja
else
	@echo "Clang or lld not found: no ninja for AArch64 (sudo apt install clang lld)"
endif

ninja64-test: iso64 user64 cprogs64 tcc64 ninja64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) APPEND=$(USER_BIN)/append SH=$(C_BIN)/sh $(KERNEL64_DIR)/scripts/ninja-test.sh x86_64 $(ISO64_IMG) $(NINJA64_LOG).disk $(NINJA64_LOG) $(TCC_X86_DIR) $(LIBC_A) $(NINJA_X86_DIR)/ninja
	@echo "ninja64-test passed"
else
	@echo "FAIL: ninja needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-ninja-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tcc-aarch64 ninja-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) APPEND=$(A64_USER_BIN)/append SH=$(C_A64_BIN)/sh $(KERNEL64_DIR)/scripts/ninja-test.sh aarch64 $(KERNEL_A64_IMAGE) $(NINJA_A64_LOG).disk $(NINJA_A64_LOG) $(TCC_A64_DIR) $(C_A64_BIN)/libc.a $(NINJA_A64_DIR)/ninja
	@echo "aarch64-ninja-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 ninja boot is not run"
endif

# CMake 4.2.3 (ports/cmake, K263): cmake, ctest and cpack, built from
# CMake's own CMakeLists (cmake-2) by a bootstrap cmake on the host,
# from the release - downloaded once into host-tools/, checked by its
# SHA-256 and changed by ports/cmake/cmake-taaj.patch (no fork:
# posix_spawn, in libuv and kwsys) - with the libraries CMake bundles
# (curl without TLS). tools/build-cmake.sh says how. cmake64-test
# configures a project with tcc there - a static library and a program -
# builds it with ninja, runs it, tests it with ctest and packs it with
# cpack.
.PHONY: cmake64 cmake-aarch64 cmake64-test aarch64-cmake-test
CMAKE_X86_DIR = $(BUILD_DIR)/cmake/x86_64
CMAKE_A64_DIR = $(BUILD_DIR)/cmake/aarch64
CMAKE_SRC     = $(BUILD_DIR)/cmake/cmake-4.2.3
CMAKE64_LOG   = $(BUILD_DIR)/cmake64.log
CMAKE_A64_LOG = $(BUILD_DIR)/aarch64/cmake.log
cmake64: cxx64
ifeq ($(HAVE_CC),yes)
	@tools/build-cmake.sh x86_64 $(CMAKE_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_CXXFLAGS)" "$(TAAJ_CXX_LDFLAGS)" $(CXX_X86_DIR)/libc++.a $(LIBC_A)
else
	@echo "Clang or lld not found: no cmake (sudo apt install clang lld)"
endif

cmake-aarch64: cxx-aarch64
ifeq ($(HAVE_CC),yes)
	@tools/build-cmake.sh aarch64 $(CMAKE_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_CXXFLAGS)" "$(TAAJ_A64_CXX_LDFLAGS)" $(CXX_A64_DIR)/libc++.a $(C_A64_BIN)/libc.a
else
	@echo "Clang or lld not found: no cmake for AArch64 (sudo apt install clang lld)"
endif

cmake64-test: iso64 user64 cprogs64 tcc64 ninja64 cmake64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) APPEND=$(USER_BIN)/append SH=$(C_BIN)/sh NINJA=$(NINJA_X86_DIR)/ninja $(KERNEL64_DIR)/scripts/cmake-test.sh x86_64 $(ISO64_IMG) $(CMAKE64_LOG).disk $(CMAKE64_LOG) $(TCC_X86_DIR) $(LIBC_A) $(CMAKE_X86_DIR)/cmake $(CMAKE_SRC)
	@echo "cmake64-test passed"
else
	@echo "FAIL: cmake needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-cmake-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tcc-aarch64 ninja-aarch64 cmake-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) APPEND=$(A64_USER_BIN)/append SH=$(C_A64_BIN)/sh NINJA=$(NINJA_A64_DIR)/ninja $(KERNEL64_DIR)/scripts/cmake-test.sh aarch64 $(KERNEL_A64_IMAGE) $(CMAKE_A64_LOG).disk $(CMAKE_A64_LOG) $(TCC_A64_DIR) $(C_A64_BIN)/libc.a $(CMAKE_A64_DIR)/cmake $(CMAKE_SRC)
	@echo "aarch64-cmake-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 cmake boot is not run"
endif

# Mesa 25.0.7 (ports/mesa, K230, mesa-1): OpenGL by Mesa's software
# renderer, softpipe, behind OSMesa (drawing into a program's memory),
# built static by Mesa's own Meson build with a cross file for TheTaaJ
# - downloaded once into host-tools/ with Meson and Mako, each checked by
# its SHA-256, and changed by ports/mesa/patches. Makes libOSMesa.a and
# Mesa's libraries under it, and the first program, osmesa-test (a
# triangle drawn and checked); and (mesa-3) glspin, a cube turning in a
# window, through libglwindow.a (ports/mesa/glwindow.c). mesa-host
# builds the same for this machine and runs osmesa-test and glspin
# --headless there: the pictures TheTaaJ's must equal.
# tools/build-mesa.sh says how. mesa-aarch64 (mesa-2) is the same for
# AArch64. Mesa's build is long (878 steps, ~900 MB) but is done once:
# again only when ports/mesa's patches or taaj-cc change (the whole
# tree), or the C library does (configured again, little recompiled).
# k230-llvmpipe-1: on the PC, llvmpipe beside softpipe and first - Mesa's
# driver that compiles its shaders to machine code with LLVM as the
# program runs (llvm-jit64's libraries), in a program whose manifest
# says `uses jit`; any other takes softpipe and says why. MESA_LLVM=yes
# builds LLVM's JIT (half an hour, once) and glslang (downloaded, so the
# network and cmake) first; =no builds softpipe alone, as before; auto,
# the default, is yes where both are built already (make llvm-jit64
# host-glslang), so a machine without them builds and tests as before.
.PHONY: mesa64 mesa-aarch64 mesa-host mesa64-test aarch64-mesa-test
MESA_LLVM    ?= auto
LLVM_JIT_X86_DIR = $(BUILD_DIR)/llvm/x86_64-jit
HOST_GLSLANG     = host-tools/glslang-16.7.0/bin/glslangValidator
MESA_LLVM_ON = $(if $(filter yes,$(MESA_LLVM)),yes,$(if $(filter auto,$(MESA_LLVM)),$(if $(wildcard $(LLVM_JIT_X86_DIR)/lib/LLVMMCJIT.a),$(if $(wildcard $(HOST_GLSLANG)),yes))))
MESA_X86_DIR  = $(BUILD_DIR)/mesa/x86_64
MESA_A64_DIR  = $(BUILD_DIR)/mesa/aarch64
MESA_HOST_DIR = $(BUILD_DIR)/mesa/host
MESA64_LOG    = $(BUILD_DIR)/mesa64.log
MESA_A64_LOG  = $(BUILD_DIR)/aarch64/mesa.log
mesa64: cxx64 $(if $(MESA_LLVM_ON),llvm-jit64 host-glslang)
ifeq ($(HAVE_CC),yes)
	@tools/build-mesa.sh x86_64 $(MESA_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_CXXFLAGS)" "$(TAAJ_LDFLAGS)" "$(TAAJ_CXX_LDFLAGS)" $(CXX_X86_DIR)/libc++.a $(LIBC_A) $(if $(MESA_LLVM_ON),$(LLVM_JIT_X86_DIR))
else
	@echo "Clang or lld not found: no Mesa (sudo apt install clang lld)"
endif

mesa-aarch64: cxx-aarch64
ifeq ($(HAVE_CC),yes)
	@tools/build-mesa.sh aarch64 $(MESA_A64_DIR) "$(TAAJ_A64_CFLAGS)" "$(TAAJ_A64_CXXFLAGS)" "$(TAAJ_A64_LDFLAGS)" "$(TAAJ_A64_CXX_LDFLAGS)" $(CXX_A64_DIR)/libc++.a $(C_A64_BIN)/libc.a
else
	@echo "Clang or lld not found: no Mesa for AArch64 (sudo apt install clang lld)"
endif

mesa-host: host-llvm
	@tools/build-mesa.sh host $(MESA_HOST_DIR)

# Mesa on TheTaaJ (mesa-2): osmesa-test run in a boot, its picture's
# hash the host's (ports/mesa/mesa-test.sh); then (mesa-3) glspin, GL in
# a window: its first frame on the screen the host's to the pixel,
# turned, resized and closed by the window manager's keys. Not in
# test64 by default: Mesa's first build is long (17 minutes on one
# core, 4 on four), so, as for LLVM and rustc for AArch64, test64 runs
# these only where Mesa is built already (TEST64_MESA below); the boot
# itself is short.
mesa64-test: iso64 mesa64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) ports/mesa/mesa-test.sh x86_64 $(ISO64_IMG) $(MESA64_LOG).disk $(MESA64_LOG) $(MESA_X86_DIR)/osmesa-test $(MESA_X86_DIR)/glspin
	@echo "mesa64-test passed"
else
	@echo "FAIL: Mesa needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-mesa-test: kernel-aarch64 mesa-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) ports/mesa/mesa-test.sh aarch64 $(KERNEL_A64_IMAGE) $(MESA_A64_LOG).disk $(MESA_A64_LOG) $(MESA_A64_DIR)/osmesa-test $(MESA_A64_DIR)/glspin
	@echo "aarch64-mesa-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 Mesa boot is not run"
endif

# LLVM's JIT on TheTaaJ (K230, k230-llvmpipe-1): llvmjit
# (ports/llvm/taaj/llvmjit.cpp) compiles a function with MCJIT and with
# ORC, as llvmpipe does, runs it, and checks W^X on the code LLVM made -
# linked with llvm-jit64's libraries, its stack 8 MiB (tools/set-stack.py)
# as LLVM's tools'.
.PHONY: llvmjit64 llvmpipe64-test
LLVMJIT_X86 = $(LLVM_JIT_X86_DIR)/bin/llvmjit
llvmjit64: llvm-jit64
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(LLVM_JIT_X86_DIR)/bin
	@echo "  CXX     llvmjit"
	@clang++ $(TAAJ_LLVM_CXXFLAGS) -D__STDC_CONSTANT_MACROS -D__STDC_FORMAT_MACROS -D__STDC_LIMIT_MACROS -DNDEBUG \
	    -include cctype -include ctime -I$(LLVM_JIT_X86_DIR)/gen/include -Iports/llvm/llvm/include \
	    -c ports/llvm/taaj/llvmjit.cpp -o $(LLVM_JIT_X86_DIR)/bin/llvmjit.o
	@ld.lld $(TAAJ_CXX_LDFLAGS) $(LLVM_JIT_X86_DIR)/bin/llvmjit.o --start-group $(LLVM_JIT_X86_DIR)/lib/LLVM*.a --end-group \
	    $(CXX_X86_DIR)/libc++.a $(LIBC_A) -o $(LLVMJIT_X86).new
	@python3 tools/set-stack.py $(LLVMJIT_X86).new 8388608
	@mv $(LLVMJIT_X86).new $(LLVMJIT_X86)
	@echo "  LD      $(LLVMJIT_X86) ($$(wc -c < $(LLVMJIT_X86)) bytes)"
else
	@echo "Clang or lld not found: no llvmjit (sudo apt install clang lld)"
endif

# llvmpipe on TheTaaJ (k230-llvmpipe-1, ports/mesa/llvmpipe-test.sh):
# llvmjit's checks; osmesa-test, which has no jit handle, told so and
# drawing with softpipe; glspin (`uses jit`) on llvmpipe by default and
# on softpipe when asked, both first frames on the screen and close
# (the same cube, not the same bits), and each timed: the speed-up; and
# vkspin, the cube through Vulkan on lavapipe (static, linked in), near
# glspin's frame on llvmpipe and timed. Where LLVM's JIT and glslang are
# not built yet, `make llvmpipe64-test MESA_LLVM=yes` builds them.
LLVMPIPE64_LOG = $(BUILD_DIR)/llvmpipe64.log
llvmpipe64-test: iso64 $(if $(MESA_LLVM_ON),mesa64 llvmjit64) tfstool-rs
ifeq ($(HAVE_CC),yes)
	@$(if $(MESA_LLVM_ON),true,echo "FAIL: llvmpipe64-test needs Mesa with LLVM: make llvmpipe64-test MESA_LLVM=yes (builds LLVM's JIT and glslang)"; exit 1)
	@TFSTOOL=$(TFSTOOL_RS) ports/mesa/llvmpipe-test.sh $(ISO64_IMG) $(LLVMPIPE64_LOG).disk $(LLVMPIPE64_LOG) \
	    $(MESA_X86_DIR)/osmesa-test $(MESA_X86_DIR)/glspin $(LLVMJIT_X86) $(MESA_X86_DIR)/vkspin
	@echo "llvmpipe64-test passed"
else
	@echo "FAIL: llvmpipe needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# Qt 6.8.3 (ports/qt, K275's GTK/Qt part; Qt first, 6.8 LTS, static:
# the user's choice, 2026-12-26): qtbase's QtCore, QtGui and QtWidgets
# as static libraries for TheTaaJ, with the FreeType, HarfBuzz, libpng,
# PCRE2 and zlib qtbase bundles, built by Qt's own CMake build with the
# host's cmake - after Qt's tools (moc, rcc, uic) are built for the host
# from the same release, downloaded once into host-tools/, checked by its
# SHA-256 and changed by ports/qt/qtbase-taaj.patch. tools/build-qt.sh
# says how. The first build is long (~25 minutes at -j6) and is done
# once: again only when the patch or the script changes, or the C
# library does. Not in test64.
.PHONY: qt64
QT_X86_DIR = $(BUILD_DIR)/qt/x86_64
qt64: cxx64
ifeq ($(HAVE_CC),yes)
	$(need-host-llvm)
	@tools/build-qt.sh x86_64 $(QT_X86_DIR) "$(TAAJ_CFLAGS)" "$(TAAJ_CXXFLAGS)" "$(TAAJ_CXX_LDFLAGS)" $(CXX_X86_DIR)/libc++.a $(LIBC_A)
else
	@echo "Clang or lld not found: no Qt (sudo apt install clang lld)"
endif

# The plugin's logic on the host (qt-1): what the display's events
# become for Qt, pixels copied into the window, frames paced -
# ports/qt/qpa/taajlogic.cpp, with Qt's headers from the host's Qt that
# qt64 builds (build/qt/host) and no Qt library.
.PHONY: qt-qpa-host-test qt64-test
QT_HOST_INCLUDE = $(BUILD_DIR)/qt/host/include
# The system's compiler, as for the other host tests (tools-check).
qt-qpa-host-test: PATH := $(SYSTEM_PATH)
qt-qpa-host-test:
	@[ -f $(QT_HOST_INCLUDE)/QtCore/qnamespace.h ] || { echo "Qt's headers for the host are not built: make qt64 first"; exit 1; }
	@mkdir -p $(BUILD_DIR)/qt/logic
	@c++ -std=c++17 -O1 -Wall -Wextra -Werror -I$(QT_HOST_INCLUDE) -I$(QT_HOST_INCLUDE)/QtCore -Iports/qt/qpa \
	    ports/qt/qpa/logic-test.cpp ports/qt/qpa/taajlogic.cpp -o $(BUILD_DIR)/qt/logic/logic-test
	@$(BUILD_DIR)/qt/logic/logic-test

# qtdemo in a boot (ports/qt/qt-test.sh): Qt's window through the
# display, typed in, clicked, the wheel, copy and paste by the display's
# keys, closed by Alt+F4; the window's picture checked (qt-check.py).
QT64_LOG = $(BUILD_DIR)/qt64.log
qt64-test: iso64 qt64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) ports/qt/qt-test.sh $(ISO64_IMG) $(QT64_LOG).disk $(QT64_LOG) $(QT_X86_DIR)/qtdemo
	@echo "qt64-test passed"

# A C++ project under CMake on TheTaaJ, with TheTaaJ's own clang++
# (cmake-3): cmake finds and identifies clang++ by itself
# (Platform/TheTaaJ-Clang-CXX.cmake), ninja - and then make, with CMake's
# Makefiles - build a static library and a program using std::map and
# exceptions, which runs, and ctest tests it (scripts/cmake-cxx-test.sh).
# It needs TheTaaJ's LLVM (make llvm64: the first build is long and big).
.PHONY: cmake-cxx64-test aarch64-cmake-cxx-test
CMAKE_CXX64_LOG   = $(BUILD_DIR)/cmake-cxx64.log
CMAKE_CXX_A64_LOG = $(BUILD_DIR)/aarch64/cmake-cxx.log
cmake-cxx64-test: iso64 user64 cprogs64 tcc64 ninja64 pdpmake64 cmake64 llvm64 cxx64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) SH=$(C_BIN)/sh NINJA=$(NINJA_X86_DIR)/ninja MAKE=$(C_BIN)/make $(KERNEL64_DIR)/scripts/cmake-cxx-test.sh x86_64 \
	    $(ISO64_IMG) $(CMAKE_CXX64_LOG).disk $(CMAKE_CXX64_LOG) $(LLVM_X86_DIR)/bin $(CXX_X86_DIR) $(TCC_X86_DIR) $(LIBC_A) $(CMAKE_X86_DIR)/cmake $(CMAKE_SRC)
	@echo "cmake-cxx64-test passed"
else
	@echo "FAIL: cmake and clang need clang and lld on the host (sudo apt install clang lld)"; exit 1
endif

aarch64-cmake-cxx-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tcc-aarch64 ninja-aarch64 pdpmake-aarch64 cmake-aarch64 llvm-aarch64 cxx-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) SH=$(C_A64_BIN)/sh NINJA=$(NINJA_A64_DIR)/ninja MAKE=$(C_A64_BIN)/make $(KERNEL64_DIR)/scripts/cmake-cxx-test.sh aarch64 \
	    $(KERNEL_A64_IMAGE) $(CMAKE_CXX_A64_LOG).disk $(CMAKE_CXX_A64_LOG) $(LLVM_A64_DIR)/bin $(CXX_A64_DIR) $(TCC_A64_DIR) $(C_A64_BIN)/libc.a $(CMAKE_A64_DIR)/cmake $(CMAKE_SRC)
	@echo "aarch64-cmake-cxx-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 cmake and clang boot is not run"
endif

# cargo on TheTaaJ (ports/cargo, K261): Rust 1.100.0's cargo, cross-
# compiled from the release tools/build-rustc.sh built rustc from - its
# own sources and vendored crates, nothing downloaded - with no SSH or
# HTTP/2, and curl's TLS TheTaaJ's own (ports/cargo/cargo-taaj.patch,
# curl-taaj-tls.c: k261-tls-1).
# tools/build-cargo.sh says how. It needs that release built (make
# rustc64, half an hour the first time) and the host's rustup 1.100.0.
# cargo64-test builds a project with one vendored dependency on TheTaaJ,
# with TheTaaJ's rustc and lld (make llvm64), runs it and its tests,
# and builds it again after an edit, incremental (cargo-2).
.PHONY: cargo64 cargo64-test
CARGO_DIR     = $(BUILD_DIR)/cargo
CARGO64_LOG   = $(BUILD_DIR)/cargo64.log
CARGO_RELEASE = host-tools/rustc-1.100.0/build/x86_64-unknown-linux-gnu
# std for each TheTaaJ, as tools/build-rustc.sh keeps it.
CARGO_STD     = host-tools/rustc-1.100.0/build/taaj-sysroot
# rustc for TheTaaJ: x.py's stage 2, or where x.py's cargo left it.
# lld for TheTaaJ (make llvm64), unless given: CARGO_LLD=path.
CARGO_LLD    ?= $(LLVM_X86_DIR)/bin/lld
CARGO_RUSTC   = $(firstword $(wildcard $(RUSTC_TAAJ) $(CARGO_RELEASE)/stage2-rustc/x86_64-unknown-taaj/release/rustc-main) $(RUSTC_TAAJ))
cargo64: cxx64
ifeq ($(HAVE_CC),yes)
	@nice -n 19 tools/build-cargo.sh $(CARGO_DIR)
else
	@echo "FAIL: cargo for TheTaaJ needs clang and lld (sudo apt install clang lld)"; exit 1
endif

cargo64-test: iso64 user64 cprogs64 tfstool-rs cargo64
	$(call make-test-disk,$(CARGO64_LOG).disk,163840)
	$(call sign-disk-for,$(CARGO64_LOG).disk,cargo=$(CARGO_DIR)/cargo rustc=$(CARGO_RUSTC))
	@TFSTOOL=$(TFSTOOL_RS) APPEND=$(USER_BIN)/append STD_STAMP=$(CARGO_STD)/x86_64-unknown-taaj/libstd-stamp \
	    $(KERNEL64_DIR)/scripts/cargo-test.sh $(ISO64_IMG) $(CARGO64_LOG).disk $(CARGO64_LOG) \
	    $(CARGO_DIR)/cargo $(CARGO_RUSTC) $(CARGO_STD)/x86_64-unknown-taaj/lib/rustlib/x86_64-unknown-taaj/lib \
	    $(CARGO_LLD) $(CARGO_DIR)/lib
	@echo "cargo64-test passed"

# The disks the same bytes (repro-2, J25/J97): TaajFS disks made twice
# from this tree's programs, in two places (build/repro-disk/one and
# .../two/a/longer/place), at two times, with REPRO_DISKS=yes and one
# signing key made for the test, then compared byte for byte
# (tools/repro-disk-compare.sh: the first offset apart, its block, and
# the bytes on each side). The disks: a test disk (make-test-disk: the
# packages, /bin/signed, the time zones), a run disk's own files
# (put-zoneinfo's whole database, roots, fonts, site, /bin/signed), and a
# GPT disk around the test disk's volume. Host only, about 80 s,
# about 150 MB while it runs (removed after a pass). Each place's disks
# are made by a make of their own, so nothing of the first is reused.
REPRO_DISK_DIR = $(BUILD_DIR)/repro-disk
.PHONY: repro-disk-test repro-disks
repro-disk-test: user64 cprogs64 tfstool-rs roots
ifeq ($(SOURCE_DATE_EPOCH),)
	@echo "FAIL: repro-disk-test needs SOURCE_DATE_EPOCH (a git checkout, or given)"; exit 1
endif
	@rm -rf $(REPRO_DISK_DIR) && mkdir -p $(REPRO_DISK_DIR)
	@$(PKGTOOL) key $(REPRO_DISK_DIR)/signing > /dev/null
	@$(MAKE) --no-print-directory repro-disks REPRO_DISKS=yes SIGNING_KEY=$(REPRO_DISK_DIR)/signing REPRO_DISK_AT=$(REPRO_DISK_DIR)/one
	@sleep 1.1
	@$(MAKE) --no-print-directory repro-disks REPRO_DISKS=yes SIGNING_KEY=$(REPRO_DISK_DIR)/signing REPRO_DISK_AT=$(REPRO_DISK_DIR)/two/a/longer/place
	@for disk in test.disk run.disk gpt.disk; do \
	    tools/repro-disk-compare.sh $(REPRO_DISK_DIR)/one/$$disk $(REPRO_DISK_DIR)/two/a/longer/place/$$disk || exit 1; \
	done
	@rm -rf $(REPRO_DISK_DIR)
	@echo "repro-disk-test passed"

# The disks of one place (repro-disk-test; REPRO_DISK_AT, a directory).
# repro-test-disk: its test.disk alone (diskbuild-test's reference).
define repro-test-disk
	@[ -n "$(REPRO_DISK_AT)" ] || { echo "usage: make $@ REPRO_DISK_AT=DIR (repro-disk-test and diskbuild-test run it)"; exit 2; }
	@mkdir -p $(REPRO_DISK_AT)
	$(call make-test-disk,$(REPRO_DISK_AT)/test.disk)
	@rm -f $(REPRO_DISK_AT)/test.disk.tosign $(REPRO_DISK_AT)/test.disk.welcome $(REPRO_DISK_AT)/test.disk.broken $(REPRO_DISK_AT)/test.disk.long $(REPRO_DISK_AT)/test.disk.readme
endef
.PHONY: repro-test-disk repro-a64-test-disk
repro-test-disk:
	$(repro-test-disk)
# AArch64's test disk (aarch64-test-disk's recipe: its programs, its
# size) in the same mode, as test.disk (a volume's id is made from its
# file's name): the reference of the self-build's AArch64 driver
# (selfbuild-a64-1, tools/self-build-reference.sh).
repro-a64-test-disk:
	@[ -n "$(REPRO_DISK_AT)" ] || { echo "usage: make $@ REPRO_DISK_AT=DIR REPRO_DISKS=yes (aarch64-self-build-plan-test runs it)"; exit 2; }
	@mkdir -p $(REPRO_DISK_AT)
	$(call make-test-disk-from,$(REPRO_DISK_AT)/test.disk,$(A64_USER_BIN),$(C_A64_BIN),$(BOOT_TEST_DISK_BLOCKS))
	@rm -f $(REPRO_DISK_AT)/test.disk.tosign $(REPRO_DISK_AT)/test.disk.welcome $(REPRO_DISK_AT)/test.disk.broken $(REPRO_DISK_AT)/test.disk.long $(REPRO_DISK_AT)/test.disk.readme
repro-disks: $(IPADIC_WORDS)
	$(repro-test-disk)
	@$(TFSTOOL_RS) mkfs $(REPRO_DISK_AT)/run.disk $(RUN_DISK_BLOCKS) > /dev/null && truncate -s $$(($(RUN_DISK_BLOCKS) * 4096)) $(REPRO_DISK_AT)/run.disk
	@rm -f $(REPRO_DISK_AT)/run.disk.tosign $(REPRO_DISK_AT)/run.disk.topack
	@for program in $(DISK_PROGRAMS); do \
	    $(call put-signed-program,$(REPRO_DISK_AT)/run.disk,$$program,$(USER_BIN)/$$program) || exit 1; \
	done
	@TFSTOOL=$(TFSTOOL_RS) tools/put-zoneinfo.sh $(REPRO_DISK_AT)/run.disk > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) tools/put-hosts.sh $(REPRO_DISK_AT)/run.disk
	@TFSTOOL=$(TFSTOOL_RS) tools/put-roots.sh $(REPRO_DISK_AT)/run.disk $(ROOTS_DIR) > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) tools/put-fonts.sh $(REPRO_DISK_AT)/run.disk > /dev/null
	$(call put-site,$(REPRO_DISK_AT)/run.disk)
	$(call put-complete,$(REPRO_DISK_AT)/run.disk)
	$(call install-run-packages,$(REPRO_DISK_AT)/run.disk)
	$(call sign-run-disk,$(REPRO_DISK_AT)/run.disk)
	@rm -f $(REPRO_DISK_AT)/run.disk.tosign
	@$(TFSTOOL_RS) gpt $(REPRO_DISK_AT)/gpt.disk $(REPRO_DISK_AT)/test.disk

# tfstool and pkgtool for TheTaaJ (selfbuild-5, J97/J25 step 5): both
# built with Rust's std for TheTaaJ (J15, rust-std), as rusthello is - the
# same libraries (rust-std-libs), the same target - and through
# tools/rustc-remap.sh, so that neither says where it was built. In a
# target directory of their own, under the std's stamp, beside
# rusthello's. Each is then RUST_STD_DIR/NAME-ARCH, checked by
# tools/disktools-check.sh: a static TheTaaJ program, with TheTaaJ's libc,
# none of this machine's paths in it.
# crypto's audited C is build/crypto-c/ARCH (buildrs-1; the same code as
# the programs'): RUSTFLAGS replaces every configuration's rustflags, so
# its place is said here (-L native=...).
DISKTOOLS_DIR = $(RUST_STD_DIR)/tools
# DIR/NAME: tools/DIR's crate, its program NAME. mkiso and esptool
# (selfbuild-6): TheTaaJ makes its own ISO and the EFI partition in it.
# rustc-remap (selfbuild-7): the rustc wrapper of TheTaaJ's build of
# itself, tools/rustc-remap.sh's mappings as a program.
DISK_TOOLS = tfstool-rs/tfstool pkgtool/pkgtool mkiso/mkiso esptool/esptool rustc-remap/rustc-remap
.PHONY: disktools64 disktools-aarch64
define disk-tools
	$(call rust-std-libs,$(1),$(2),$(3))
	@stamp=$$(cut -c1-16 $(RUST_TAAJ)/.taaj-stamp) && for tool in $(DISK_TOOLS); do \
	    name=$${tool#*/}; built=$(abspath $(DISKTOOLS_DIR))/$$stamp/$(1)-unknown-taaj/release/$$name; \
	    [ $(RUST_STD_DIR)/$$name-$(1) -nt $(2)/libc.a ] || rm -f $$built; \
	    echo "  CARGO   $$name for $(1)-unknown-taaj"; \
	    (cd tools/$${tool%/*} && RUSTC=$(abspath $(RUST_TAAJ))/bin/rustc RUSTC_WRAPPER=$(abspath tools/rustc-remap.sh) \
	        RUSTFLAGS="-L $(abspath $(RUST_STD_DIR))/$(1) -C link-arg=-T$(abspath user/cxx.ld) -C link-arg=-lunwind -L native=$(abspath $(CRYPTO_C_DIR))/$(1)" \
	        $(abspath $(RUST_TAAJ))/bin/cargo build --release -q --offline -Zbuild-std=std,panic_unwind -Zjson-target-spec \
	        --target $(abspath ports/rust/$(1)-unknown-taaj.json) --target-dir $(abspath $(DISKTOOLS_DIR))/$$stamp) || exit 1; \
	    cp $$built $(RUST_STD_DIR)/$$name-$(1) || exit 1; \
	done
	@tools/disktools-check.sh $(1) $(foreach t,$(DISK_TOOLS),$(RUST_STD_DIR)/$(notdir $(t))-$(1))
endef

disktools64: rust-std libc64 cxx64 $(CRYPTO_C_DIR)/x86_64/libtaaj_audited.a
	$(call disk-tools,x86_64,$(C_BIN),$(CXX_X86_DIR))

disktools-aarch64: rust-std cprogs-aarch64 cxx-aarch64 $(CRYPTO_C_DIR)/aarch64/libtaaj_audited.a
	$(call disk-tools,aarch64,$(C_A64_BIN),$(CXX_A64_DIR))

# TheTaaJ makes a disk the host made, byte for byte (selfbuild-5): the
# test disk of repro-disks (make-test-disk in the reproducible mode, with
# one signing key) made on TheTaaJ by its own tfstool and pkgtool.
# tools/diskbuild-plan.sh writes the recipe's inputs and its tfstool and
# pkgtool commands out as a script (make-disk.sh) in DISKBUILD_DIR/plan;
# diskbuild-plan-test runs that script on the host with the host's tools
# and compares its disk with repro-test-disk's (host only, about a
# minute: the plan must be the recipe, or the boot test means nothing).
# diskbuild-test (x86_64, a boot) does that first, then puts the plan, the
# two tools for TheTaaJ and the key on a test disk; TheTaaJ runs
# make-disk.sh there in the mode (tools/diskbuild-test.sh), and its
# test.disk is compared with the host's (tools/repro-disk-compare.sh).
# The boot disk: 256 MiB - the plan (the programs and their manifests),
# the two tools, the 32 MiB disk made, its packages' directory, and room
# for copy-on-write while tfstool writes the disk made a block at a
# time. Not in test64: a night's test.
DISKBUILD_DIR    = $(BUILD_DIR)/diskbuild
DISKBUILD_LOG    = $(BUILD_DIR)/diskbuild.log
DISKBUILD_BLOCKS = 65536
.PHONY: diskbuild-plan diskbuild-plan-test diskbuild-test
diskbuild-plan:
	@[ -n "$(SOURCE_DATE_EPOCH)" ] || { echo "FAIL: $@ needs SOURCE_DATE_EPOCH (a git checkout, or given)"; exit 1; }
	@rm -rf $(DISKBUILD_DIR) && mkdir -p $(DISKBUILD_DIR)
	@$(PKGTOOL) key $(DISKBUILD_DIR)/signing > /dev/null
	@$(MAKE) --no-print-directory repro-test-disk REPRO_DISKS=yes SIGNING_KEY=$(DISKBUILD_DIR)/signing REPRO_DISK_AT=$(DISKBUILD_DIR)/host
	@sh tools/diskbuild-plan.sh $(DISKBUILD_DIR)/plan $(USER_BIN) $(C_BIN) $(DISKBUILD_DIR)/signing $(TEST_DISK_BLOCKS) $(PACKAGE_VERSION) \
	    "$(DISK_PROGRAMS)" "$(C_PROGRAMS)" "$(TZ_TEST_ZONES)"

# The plan run on the host, in a copy (the plan itself goes to TheTaaJ
# as it was written), its disk compared with repro-test-disk's.
define diskbuild-plan-on-host
	@rm -rf $(DISKBUILD_DIR)/on-host && cp -r $(DISKBUILD_DIR)/plan $(DISKBUILD_DIR)/on-host
	@cd $(DISKBUILD_DIR)/on-host && TAAJ_REPRODUCIBLE=1 TFSTOOL=$(abspath $(TFSTOOL_RS)) PKGTOOL=$(abspath $(PKGTOOL)) sh make-disk.sh
	@tools/repro-disk-compare.sh $(DISKBUILD_DIR)/host/test.disk $(DISKBUILD_DIR)/on-host/test.disk
	@rm -rf $(DISKBUILD_DIR)/on-host
endef

diskbuild-plan-test: user64 cprogs64 tfstool-rs
	@$(MAKE) --no-print-directory diskbuild-plan
	$(diskbuild-plan-on-host)
	@echo "diskbuild-plan-test passed"

diskbuild-test: iso64 user64 cprogs64 tfstool-rs disktools64
	@$(MAKE) --no-print-directory diskbuild-plan
	$(diskbuild-plan-on-host)
	$(call make-test-disk,$(DISKBUILD_LOG).disk,$(DISKBUILD_BLOCKS))
	$(call sign-disk-for,$(DISKBUILD_LOG).disk,tfstool=$(RUST_STD_DIR)/tfstool-x86_64 pkgtool=$(RUST_STD_DIR)/pkgtool-x86_64)
	@TFSTOOL=$(TFSTOOL_RS) tools/diskbuild-test.sh $(ISO64_IMG) $(DISKBUILD_LOG).disk $(DISKBUILD_LOG) \
	    $(RUST_STD_DIR)/tfstool-x86_64 $(RUST_STD_DIR)/pkgtool-x86_64 $(DISKBUILD_DIR)/plan $(DISKBUILD_DIR)/host/test.disk
	@echo "diskbuild-test passed"

# The same bytes from any checkout (repro-1, J25/J97's host half): the
# tree copied to two places and built twice there from nothing, every
# output compared, byte for byte - the PC's ISOs (the tests' and make
# run64's), the kernels, the loaders, the C programs, AArch64's Image
# and ESP (kernel/kernel64/scripts/repro-test.sh says how and why).
# About 10 minutes and 2 GB on the host, no boot; REPRO_TARGETS chooses
# other make targets to build and compare.
REPRO64_LOG = $(BUILD_DIR)/repro-64
REPRO_TARGETS ?= iso64 run-iso64 cprogs64 kernel-aarch64 aarch64-esp
.PHONY: repro64-test
repro64-test:
	@HOST_LLVM=$(HOST_LLVM) $(KERNEL64_DIR)/scripts/repro-test.sh $(CURDIR) $(REPRO64_LOG) $(REPRO_TARGETS)
	@echo "repro64-test passed"

# TheTaaJ builds its own kernel with cargo (J22 step 1, kernel-build-1;
# tools/kernel-build-test.sh): TheKernel's kernel64 for x86_64-unknown-none
# by cargo and rustc on TheTaaJ, offline, from the same tree at the same
# place as the host's cargo 1.100.0 builds it - the two ELFs byte for byte.
# Needs cargo64 and rustc64 (an hour and 15 GB the first time); not in
# the night test, as cargo64-test is not.
KERNEL_BUILD_LOG = $(BUILD_DIR)/kernel-build.log
.PHONY: kernel-build-test
kernel-build-test: iso64 user64 cprogs64 tfstool-rs cargo64
	$(call make-test-disk,$(KERNEL_BUILD_LOG).disk,163840)
	$(call sign-disk-for,$(KERNEL_BUILD_LOG).disk,cargo=$(CARGO_DIR)/cargo rustc=$(CARGO_RUSTC))
	@TFSTOOL=$(TFSTOOL_RS) tools/kernel-build-test.sh $(ISO64_IMG) $(KERNEL_BUILD_LOG).disk $(KERNEL_BUILD_LOG) \
	    $(CARGO_DIR)/cargo $(CARGO_RUSTC) $(CARGO_STD)/x86_64-unknown-taaj/lib/rustlib/x86_64-unknown-taaj/lib \
	    $(CARGO_LLD) $(CARGO_DIR)/lib
	@echo "kernel-build-test passed"

# TheTaaJ builds its own programs with cargo (J22 step 2, user-build-1;
# tools/user-build-test.sh): every program of user/ by cargo and rustc on
# TheTaaJ, offline, core and alloc from Rust's sources, crypto's C by
# TheTaaJ's clang and llvm-ar, every path mapped as make's build maps it
# (selfbuild-1). Built here the way TheTaaJ builds them, told TheTaaJ's
# host, the programs are make's own bytes (step 1 of the test, before the
# boot); TheTaaJ's must be make's own bytes too, all of them (buildrs-1:
# no build scripts, so the builder's name is in no crate's hashes). Needs
# cargo64, rustc64 and llvm64; not in the night test, as cargo64-test is not.
USER_BUILD_LOG = $(BUILD_DIR)/user-build.log
.PHONY: user-build-test
user-build-test: iso64 user64 cprogs64 tfstool-rs cargo64 llvm64
	$(call make-test-disk,$(USER_BUILD_LOG).disk,393216)
	$(call sign-disk-for,$(USER_BUILD_LOG).disk,cargo=$(CARGO_DIR)/cargo rustc=$(CARGO_RUSTC))
	@TFSTOOL=$(TFSTOOL_RS) tools/user-build-test.sh $(ISO64_IMG) $(USER_BUILD_LOG).disk $(USER_BUILD_LOG) \
	    $(CARGO_DIR)/cargo $(CARGO_RUSTC) $(CARGO_STD)/x86_64-unknown-taaj/lib/rustlib/x86_64-unknown-taaj/lib \
	    $(LLVM_X86_DIR)/bin $(CARGO_DIR)/lib
	@echo "user-build-test passed"

# R5's shape on the host (J22, small-tools-1): tools/rustc-recipe.mk
# drives rustc crate by crate with no cargo (tools/esptool and the FAT
# crate); the check builds them with cargo too and compares the programs,
# byte for byte but the symbols' names (cargo's -C metadata hashes) and
# the build id over them. A few seconds; host only.
.PHONY: rustc-recipe-check
rustc-recipe-check:
	@sh tools/rustc-recipe-check.sh

# The same on AArch64 (selfbuild-a64-1; tools/user-build-test.sh with
# ARCH=aarch64, tools/selfbuild-arch.sh): user-aarch64's programs
# (USER_A64_BINS, by name: a few are the PC's alone) by cargo-aarch64
# and rustc-aarch64 on an AArch64 TheTaaJ, under TCG - every one make's.
# The disk as the PC's: 1.5 GiB (the host's AArch64 build of user/
# measured 264 MB of target/, the PC's 273 MB). The limit: 25200 s (7
# hours) - the host built crypto's C and user/ for AArch64 in 110 s, and
# AArch64 TheTaaJ under TCG takes about 45 times the host's time, five
# times that (tools/selfbuild-arch.sh). Not in test64.
# aarch64-user-build-host-test is its first step alone, no boot: the
# copy built here as TheTaaJ builds it, told aarch64-unknown-taaj, every
# program make's (about as long as make user-aarch64 from nothing).
USER_BUILD_A64_LOG = $(BUILD_DIR)/aarch64/user-build.log
.PHONY: aarch64-user-build-test aarch64-user-build-host-test
aarch64-user-build-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs cargo-aarch64 llvm-aarch64
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(USER_BUILD_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),393216)
	$(call sign-disk-for,$(USER_BUILD_A64_LOG).disk,cargo=$(CARGO_A64_DIR)/cargo rustc=$(RUSTC_TAAJ_A64))
	@ARCH=aarch64 BINS="$(USER_A64_BINS)" TFSTOOL=$(TFSTOOL_RS) tools/user-build-test.sh $(KERNEL_A64_IMAGE) \
	    $(USER_BUILD_A64_LOG).disk $(USER_BUILD_A64_LOG) $(CARGO_A64_DIR)/cargo $(RUSTC_TAAJ_A64) \
	    $(CARGO_STD)/aarch64-unknown-taaj/lib/rustlib/aarch64-unknown-taaj/lib $(LLVM_A64_DIR)/bin $(CARGO_A64_DIR)/lib
	@echo "aarch64-user-build-test passed"
aarch64-user-build-host-test: user-aarch64
	@mkdir -p $(BUILD_DIR)/aarch64
	@HOST_ONLY=1 ARCH=aarch64 BINS="$(USER_A64_BINS)" tools/user-build-test.sh none none $(BUILD_DIR)/aarch64/user-build-host.log \
	    none none none none none
	@echo "aarch64-user-build-host-test passed"

# The same, on this machine only (selfbuild-1; no boot, about as long as
# make user64): the copy of the tree TheTaaJ gets (tools/user-build-tree.sh)
# built at another place the way TheTaaJ builds it (tools/user-build-sim.sh:
# the path mappings as rustflags, tools/rustc-remap-flags.sh; Rust's
# library in a sysroot of its own; told TheTaaJ's host and linked by LLVM
# 23.1.5's ld.lld, as on TheTaaJ, since buildrs-1 made that possible) -
# every program make's own bytes. Needs rustc64's vendored crates
# (host-tools/rustc-1.100.0/vendor).
USER_BUILD_SIM = $(BUILD_DIR)/user-build-sim
.PHONY: user-build-sim-test
user-build-sim-test: user64
	@rm -rf $(USER_BUILD_SIM) && mkdir -p $(USER_BUILD_SIM)
	@tools/user-build-tree.sh $(CURDIR)/$(USER_BUILD_SIM)/copy
	@COMPARE=$(CURDIR)/$(USER_BIN) LINKER=$(HOST_LLVM)/bin/ld.lld tools/user-build-sim.sh $(CURDIR)/$(USER_BUILD_SIM)/copy $(CURDIR)/$(USER_BUILD_SIM)/place $(CURDIR)/$(USER_BUILD_SIM)/out as-taaj
	@rm -rf $(USER_BUILD_SIM)
	@echo "user-build-sim-test passed"

# TheTaaJ builds its own C library (selfbuild-2, J97 step 2): libc.a and
# the C programs by clang, llvm-objcopy, llvm-nm, llvm-ar and ld.lld on
# TheTaaJ (llvm64's), the Rust half by cargo there - each the host's,
# byte for byte. TheTaaJ's make is pdpmake, and this Makefile is GNU
# make's: so the host writes libc64's and cprogs64's commands out as a
# script for TheTaaJ's sh (tools/selfbuild-libc.py), from the variables
# below - each word as the recipes' shell sees it - so the script is
# the Makefile's build and cannot drift from it. One for each CPU:
#   build/selfbuild/libc-build-x86_64.sh, libc-build-aarch64.sh
SELFBUILD_DIR = $(BUILD_DIR)/selfbuild
# selfbuild-spec ARCH OUT RUST_A CARGO_ARGS CFLAGS LD128_FLAGS PARTS LDFLAGS PROGRAMS OBJCOPY
define selfbuild-spec
	@{ echo '== arch'; echo $(1); echo '== out'; echo $(2); echo '== rust-archive'; echo $(3); \
	   echo '== cargo-args'; printf '%s\n' $(4); echo '== cflags'; printf '%s\n' $(5); \
	   echo '== part-flags'; printf '%s\n' $(LIBC_PART_FLAGS); echo '== musl-flags'; printf '%s\n' $(LIBC_MUSL_FLAGS); \
	   echo '== ld128-flags'; printf '%s\n' $(6); echo '== parts'; printf '%s\n' $(7); \
	   echo '== objcopy'; printf '%s\n' $(10); echo '== ldflags'; printf '%s\n' $(8); \
	   echo '== programs'; printf '%s\n' $(9); } > $(SELFBUILD_DIR)/libc-$(1).spec
	@python3 -I tools/selfbuild-libc.py $(SELFBUILD_DIR)/libc-$(1).spec $(SELFBUILD_DIR)/libc-build-$(1).sh \
	    $(SELFBUILD_DIR)/libc-build-$(1).outputs
endef
# x86_64's recipe has no case for libm/ld128 (it has no such parts):
# its LD128_FLAGS are none.
.PHONY: selfbuild-libc-scripts
selfbuild-libc-scripts:
	@mkdir -p $(SELFBUILD_DIR)
	$(call selfbuild-spec,x86_64,$(C_BIN),$(LIBC_RUST_A),,$(TAAJ_CFLAGS),,$(LIBC_C_X86) $(LIBC_MEM_X86),$(TAAJ_LDFLAGS),$(C_PROGRAMS),$(LIBC_RUST_PRIVATE_X86))
	$(call selfbuild-spec,aarch64,$(C_A64_BIN),$(LIBC_A64_RUST),--target $(USER_A64_TARGET),$(TAAJ_A64_CFLAGS),$(LIBC_LD128_FLAGS),$(LIBC_C_A64),$(TAAJ_A64_LDFLAGS),$(C_A64_PROGRAMS),$(LIBC_RUST_PRIVATE))

# The script run on the host, before any boot (tools/libc-build-host-
# test.sh): the tree's sources copied to another directory, the script
# run there by TheTaaJ's own shell language (libc/src/sh.rs, built for
# the host as tools/taaj-sh-host.rs) with the host's LLVM 23.1.5 and
# cargo, and every object, libc.a and every program compared with what
# libc64 and cprogs64 made here; thin-archive.awk's members with
# thin-archive.py's. Twice: with libc/'s rustc wrapper (rustc-remap.sh,
# as make builds), and without it at one fixed place, as the boot test
# builds on both sides. A few minutes; host only.
LIBC_BUILD_HOST_DIR = /var/tmp/taaj-libc-host-test
.PHONY: libc-build-host-test aarch64-libc-build-host-test
libc-build-host-test: cprogs64 selfbuild-libc-scripts
	@mkdir -p $(SELFBUILD_DIR)
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@$(HOST_CC) -std=c11 -O2 -Wall -Wextra -Werror $(LIBC_DIR)/programs/awk.c -o $(SELFBUILD_DIR)/taaj-awk -lm
	@LLVM_OBJCOPY=$(LLVM_OBJCOPY) LLVM_NM=$(LLVM_NM) LLVM_AR=$(LLVM_AR) tools/libc-build-host-test.sh x86_64 \
	    $(SELFBUILD_DIR)/libc-build-x86_64.sh $(SELFBUILD_DIR)/taaj-sh-host $(SELFBUILD_DIR)/taaj-awk $(C_BIN) $(LIBC_BUILD_HOST_DIR)
	@echo "libc-build-host-test passed"

# The same for AArch64's script, against cprogs-aarch64's build.
aarch64-libc-build-host-test: cprogs-aarch64 selfbuild-libc-scripts
	@mkdir -p $(SELFBUILD_DIR)
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@$(HOST_CC) -std=c11 -O2 -Wall -Wextra -Werror $(LIBC_DIR)/programs/awk.c -o $(SELFBUILD_DIR)/taaj-awk -lm
	@LLVM_OBJCOPY=$(LLVM_OBJCOPY) LLVM_NM=$(LLVM_NM) LLVM_AR=$(LLVM_AR) tools/libc-build-host-test.sh aarch64 \
	    $(SELFBUILD_DIR)/libc-build-aarch64.sh $(SELFBUILD_DIR)/taaj-sh-host $(SELFBUILD_DIR)/taaj-awk $(C_A64_BIN) $(LIBC_BUILD_HOST_DIR)-aarch64
	@echo "aarch64-libc-build-host-test passed"

# The boot (tools/libc-build-test.sh): the tree, the script, cargo and
# rustc, LLVM's tools on a disk; TheTaaJ runs the script, under `time
# with programs sh`; the host runs the same script on the same tree at
# the same place (/var/tmp/taaj-libc-build: cargo hashes path crates
# outside a workspace by their absolute paths), and every C object, the
# Rust half, the archive before and after thinning, libc.a, and every
# program and its object are compared byte for byte - a mismatch says
# the first member or offset that differs. The C objects are compared
# with libc64's own too. Both sides build without libc/'s rustc wrapper
# (rustc-remap.sh, a shell script cargo would have to start: a step of
# its own on TheTaaJ), as user-build-test does. Needs cargo64, rustc64
# and llvm64 (with llvm-objcopy and llvm-nm); long, not in test64.
LIBC_BUILD_LOG = $(BUILD_DIR)/libc-build.log
.PHONY: libc-build-test
libc-build-test: iso64 user64 cprogs64 tfstool-rs cargo64 llvm64 selfbuild-libc-scripts
	$(call make-test-disk,$(LIBC_BUILD_LOG).disk,393216)
	$(call sign-disk-for,$(LIBC_BUILD_LOG).disk,cargo=$(CARGO_DIR)/cargo rustc=$(CARGO_RUSTC))
	@TFSTOOL=$(TFSTOOL_RS) tools/libc-build-test.sh $(ISO64_IMG) $(LIBC_BUILD_LOG).disk $(LIBC_BUILD_LOG) \
	    $(SELFBUILD_DIR)/libc-build-x86_64.sh $(CARGO_DIR)/cargo $(CARGO_RUSTC) \
	    $(CARGO_STD)/x86_64-unknown-taaj/lib/rustlib/x86_64-unknown-taaj/lib $(LLVM_X86_DIR)/bin $(CARGO_DIR)/lib $(C_BIN)
	@echo "libc-build-test passed"

# The same on AArch64 (selfbuild-a64-1; ARCH=aarch64, tools/selfbuild-
# arch.sh): libc-build-aarch64.sh by cargo-aarch64, rustc-aarch64 and
# llvm-aarch64 on an AArch64 TheTaaJ, under TCG, against the host's run
# and cprogs-aarch64's C objects. The disk as the PC's (libc/'s target
# 229 MB in the host's AArch64 run); the limit 9600 s (the host's 42 s
# times 45, times five: selfbuild-arch.sh). Not in test64. Its host half alone, no boot:
# aarch64-libc-build-host-test (above).
LIBC_BUILD_A64_LOG = $(BUILD_DIR)/aarch64/libc-build.log
.PHONY: aarch64-libc-build-test
aarch64-libc-build-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs cargo-aarch64 llvm-aarch64 selfbuild-libc-scripts
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(LIBC_BUILD_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),393216)
	$(call sign-disk-for,$(LIBC_BUILD_A64_LOG).disk,cargo=$(CARGO_A64_DIR)/cargo rustc=$(RUSTC_TAAJ_A64))
	@ARCH=aarch64 TFSTOOL=$(TFSTOOL_RS) tools/libc-build-test.sh $(KERNEL_A64_IMAGE) $(LIBC_BUILD_A64_LOG).disk $(LIBC_BUILD_A64_LOG) \
	    $(SELFBUILD_DIR)/libc-build-aarch64.sh $(CARGO_A64_DIR)/cargo $(RUSTC_TAAJ_A64) \
	    $(CARGO_STD)/aarch64-unknown-taaj/lib/rustlib/aarch64-unknown-taaj/lib $(LLVM_A64_DIR)/bin $(CARGO_A64_DIR)/lib $(C_A64_BIN)
	@echo "aarch64-libc-build-test passed"

# TheTaaJ builds its own loaders (selfbuild-3, J97 step 3): stage 1, the
# MBR, the disk boot sector and stage 2 by NASM, clang and ld.lld,
# BOOTX64.EFI and BOOTAA64.EFI by clang and lld-link, revision.h by the
# revision tool built for TheTaaJ - the commands TheBootloader's
# Makefiles run, as a script for TheTaaJ's sh, written from their own
# variables (tools/selfbuild-loader-vars.mk prints them; tools/selfbuild-
# loaders.py writes the script): build/selfbuild/loaders-build-ARCH.sh,
# ARCH the CPU that runs it (its revision tool's). TheTaaJ has no .git:
# the stamps a build asks git for come in build/selfbuild/stamps
# (selfbuild-stamps), copied into the script.
.PHONY: selfbuild-stamps selfbuild-loader-scripts loaders-build-host-test loaders-build-test
selfbuild-stamps:
	@mkdir -p $(SELFBUILD_DIR)
	@[ -n "$(SOURCE_DATE_EPOCH)" ] || { echo "selfbuild-stamps: no SOURCE_DATE_EPOCH: the commit's time (git), or given"; exit 1; }
	@printf '%s\n' '# The stamps of the tree (make selfbuild-stamps): what a build on the' \
	    '# host asks git for, which TheTaaJ, with no .git, is told: copied into' \
	    '# the scripts of the self-build.' \
	    'export SOURCE_DATE_EPOCH=$(SOURCE_DATE_EPOCH)' 'export TAAJ_COMMIT=$(TAAJ_COMMIT)' \
	    'export TAAJ_KERNEL_COMMIT=$(TAAJ_KERNEL_COMMIT)' 'export TAAJ_BUILD_DATE=$(TAAJ_BUILD_DATE)' > $(SELFBUILD_DIR)/stamps.tmp
	@mv $(SELFBUILD_DIR)/stamps.tmp $(SELFBUILD_DIR)/stamps
# loader-spec ARCH CFLAGS LDFLAGS LIBC: TheBootloader's Makefiles'
# variables (one file per directory first: a sub-make that fails stops
# here, not in a pipe), then the C programs' flags for ARCH.
define loader-spec
	@for d in stage1 stage2 uefi; do \
	    $(MAKE) -s --no-print-directory -C $(BOOTLOADER_DIR)/src/boot/$$d ROOT_DIR=$(abspath $(BOOTLOADER_DIR)) \
	        MONOCYPHER=$(abspath $(MONOCYPHER_DIR)) KEY_HEADER_DIR=$(abspath $(KERNEL_KEY_DIR)) \
	        -f Makefile -f $(abspath tools/selfbuild-loader-vars.mk) selfbuild-vars > $(SELFBUILD_DIR)/loader-vars-$$d || exit 1; \
	done
	@{ for d in stage1 stage2 uefi; do sed "s/^== /== $$d:/" $(SELFBUILD_DIR)/loader-vars-$$d; done; \
	   echo '== taaj-cflags'; printf '%s\n' $(2); echo '== taaj-ldflags'; printf '%s\n' $(3); \
	   echo '== libc'; echo $(4); echo '== bootloader'; echo $(abspath $(BOOTLOADER_DIR)); \
	   echo '== stamps'; cat $(SELFBUILD_DIR)/stamps; } > $(SELFBUILD_DIR)/loaders-$(1).spec
	@python3 -I tools/selfbuild-loaders.py $(SELFBUILD_DIR)/loaders-$(1).spec $(SELFBUILD_DIR)/loaders-build-$(1).sh \
	    $(SELFBUILD_DIR)/loaders-build-$(1).outputs
endef
selfbuild-loader-scripts: selfbuild-stamps
	$(call loader-spec,x86_64,$(TAAJ_CFLAGS),$(TAAJ_LDFLAGS),$(LIBC_A))
	$(call loader-spec,aarch64,$(TAAJ_A64_CFLAGS),$(TAAJ_A64_LDFLAGS),$(C_A64_BIN)/libc.a)
	@# AArch64's image's loader alone (selfbuild-a64-1): BOOTAA64.EFI, as
	@# aarch64-esp builds it - no BIOS loader, no revision tool.
	@{ cat $(SELFBUILD_DIR)/loaders-aarch64.spec; echo '== loaders'; echo BOOTAA64.EFI; } > $(SELFBUILD_DIR)/loaders-bootaa64.spec
	@python3 -I tools/selfbuild-loaders.py $(SELFBUILD_DIR)/loaders-bootaa64.spec $(SELFBUILD_DIR)/loaders-build-bootaa64.sh \
	    $(SELFBUILD_DIR)/loaders-build-bootaa64.outputs

# The script on the host, before any boot (tools/loaders-build-host-
# test.sh): the tree's sources copied elsewhere, revision.h as
# committed, the script run there by TheTaaJ's sh language (taaj-sh-host)
# with the tools TheTaaJ has, built for the host from the same sources -
# LLVM 23.1.5 and NASM 3.01 (nasm-host) - and every file compared with
# make's here: revision.h, the boot sectors, stage 2's objects and
# stage2.bin, both UEFI loaders and their objects. The AArch64 loader
# is made as aarch64-esp makes it. A minute; host only.
LOADERS_BUILD_HOST_DIR = /var/tmp/taaj-loaders-host-test
UEFI_LOADER_A64 = $(MAKE) -C $(UEFI_DIR) ROOT_DIR=$(abspath bootloader) MONOCYPHER=$(abspath $(MONOCYPHER_DIR)) \
                  KEY_HEADER_DIR=$(abspath $(KERNEL_KEY_DIR)) aarch64
loaders-build-host-test: build-bootloader uefi-loader cprogs64 nasm-host selfbuild-loader-scripts
	@$(UEFI_LOADER_A64)
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@tools/loaders-build-host-test.sh $(SELFBUILD_DIR)/loaders-build-x86_64.sh $(SELFBUILD_DIR)/taaj-sh-host \
	    $(NASM_HOST_DIR)/nasm $(BOOTLOADER_BUILD_DIR)/tools/revision/revision $(LOADERS_BUILD_HOST_DIR)
	@echo "loaders-build-host-test passed"

# The boot (tools/loaders-build-test.sh): the host test first, then its
# tree on a disk with TheTaaJ's clang, lld (as ld.lld and lld-link) and
# nasm; TheTaaJ runs the script under `time with programs sh`, and every
# file is compared with the host's run and with make's. Needs llvm64
# (its lld with the COFF linker: selfbuild-3) and nasm64; not in test64.
LOADERS_BUILD_LOG = $(BUILD_DIR)/loaders-build.log
loaders-build-test: iso64 user64 cprogs64 tfstool-rs llvm64 nasm64 nasm-host selfbuild-loader-scripts
	@$(UEFI_LOADER_A64)
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	$(call make-test-disk,$(LOADERS_BUILD_LOG).disk,131072)
	@TFSTOOL=$(TFSTOOL_RS) tools/loaders-build-test.sh $(ISO64_IMG) $(LOADERS_BUILD_LOG).disk $(LOADERS_BUILD_LOG) \
	    $(SELFBUILD_DIR)/loaders-build-x86_64.sh $(LLVM_X86_DIR)/bin $(NASM_X86_DIR)/nasm $(SELFBUILD_DIR)/taaj-sh-host \
	    $(NASM_HOST_DIR)/nasm $(BOOTLOADER_BUILD_DIR)/tools/revision/revision
	@echo "loaders-build-test passed"

# AArch64's image's loader (selfbuild-a64-1): loaders-build-bootaa64.sh,
# BOOTAA64.EFI alone (no BIOS loader, no revision tool, no NASM). The
# host's run against aarch64-esp's loader (seconds), then the boot: on
# an AArch64 TheTaaJ by llvm-aarch64's clang and lld-link, under TCG.
# The disk as the PC's (512 MiB: clang and lld, clang's headers and a
# few MB of sources); the limit an hour, AArch64's least (1.1 s on the
# host: selfbuild-arch.sh). Not in test64.
LOADERS_BUILD_A64_LOG = $(BUILD_DIR)/aarch64/loaders-build.log
.PHONY: aarch64-loaders-build-host-test aarch64-loaders-build-test
aarch64-loaders-build-host-test: aarch64-esp selfbuild-loader-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@tools/loaders-build-host-test.sh $(SELFBUILD_DIR)/loaders-build-bootaa64.sh $(SELFBUILD_DIR)/taaj-sh-host none none \
	    $(LOADERS_BUILD_HOST_DIR)-aarch64
	@echo "aarch64-loaders-build-host-test passed"
aarch64-loaders-build-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs llvm-aarch64 aarch64-esp selfbuild-loader-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(LOADERS_BUILD_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),131072)
	@ARCH=aarch64 TFSTOOL=$(TFSTOOL_RS) tools/loaders-build-test.sh $(KERNEL_A64_IMAGE) $(LOADERS_BUILD_A64_LOG).disk \
	    $(LOADERS_BUILD_A64_LOG) $(SELFBUILD_DIR)/loaders-build-bootaa64.sh $(LLVM_A64_DIR)/bin none \
	    $(SELFBUILD_DIR)/taaj-sh-host none none
	@echo "aarch64-loaders-build-test passed"

# TheTaaJ signs its own kernels (selfbuild-4, J97 step 4): kernel-sign
# (tools/kernel-sign.c, Monocypher's Ed25519) built for TheTaaJ by its
# clang and ld.lld, then run there as make runs it - kernel-key.h for the
# loaders, the PC's kernel and AArch64's image signed with the key it is
# given. A script for TheTaaJ's sh written from the Makefile's variables
# (tools/selfbuild-sign.py): build/selfbuild/sign-build-ARCH.sh, ARCH
# the CPU that runs it.
.PHONY: selfbuild-sign-scripts sign-build-host-test sign-build-test
# sign-spec ARCH CFLAGS LDFLAGS LIBC
define sign-spec
	@{ echo '== taaj-cflags'; printf '%s\n' $(2); echo '== taaj-ldflags'; printf '%s\n' $(3); echo '== libc'; echo $(4); \
	   echo '== monocypher'; echo $(MONOCYPHER_DIR); echo '== kernel'; echo $(ISO64_DIR)/kernel/kernel.elf; \
	   echo '== kernel-sig'; echo $(KERNEL64_SIG); echo '== kernel-aarch64'; echo $(KERNEL_A64_IMAGE); } > $(SELFBUILD_DIR)/sign-$(1).spec
	@python3 -I tools/selfbuild-sign.py $(SELFBUILD_DIR)/sign-$(1).spec $(SELFBUILD_DIR)/sign-build-$(1).sh $(SELFBUILD_DIR)/sign-build-$(1).outputs
endef
selfbuild-sign-scripts:
	@mkdir -p $(SELFBUILD_DIR)
	$(call sign-spec,x86_64,$(TAAJ_CFLAGS),$(TAAJ_LDFLAGS),$(LIBC_A))
	$(call sign-spec,aarch64,$(TAAJ_A64_CFLAGS),$(TAAJ_A64_LDFLAGS),$(C_A64_BIN)/libc.a)

# The script on the host (tools/sign-build-host-test.sh): in a copy of
# the tree, by TheTaaJ's sh language, with LLVM 23.1.5 and make's own
# kernel-sign (a program for TheTaaJ does not run here) given this
# tree's KERNEL_KEY, which stays where it is: kernel-key.h and both
# signatures compared with make's. Needs iso64 and aarch64-esp (the
# kernels make signed); seconds once they are built. Host only.
SIGN_BUILD_HOST_DIR = /var/tmp/taaj-sign-host-test
sign-build-host-test: iso64 aarch64-esp cprogs64 $(KERNEL_SIGN) selfbuild-sign-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@tools/sign-build-host-test.sh $(SELFBUILD_DIR)/sign-build-x86_64.sh $(SELFBUILD_DIR)/taaj-sh-host $(KERNEL_SIGN) \
	    $(KERNEL_KEY) $(SIGN_BUILD_HOST_DIR)
	@echo "sign-build-host-test passed"

# The boot (tools/sign-build-test.sh): the host test first; then a test
# key made for the boot, the tree with it on a disk with TheTaaJ's clang
# and ld.lld; TheTaaJ builds kernel-sign and runs the script; its
# kernel-sign, kernel-key.h and signatures are the host's run's with
# that key, byte for byte, and the signatures check. Needs llvm64; not
# in test64.
SIGN_BUILD_LOG = $(BUILD_DIR)/sign-build.log
sign-build-test: iso64 aarch64-esp user64 cprogs64 tfstool-rs llvm64 $(KERNEL_SIGN) selfbuild-sign-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	$(call make-test-disk,$(SIGN_BUILD_LOG).disk,131072)
	@TFSTOOL=$(TFSTOOL_RS) tools/sign-build-test.sh $(ISO64_IMG) $(SIGN_BUILD_LOG).disk $(SIGN_BUILD_LOG) \
	    $(SELFBUILD_DIR)/sign-build-x86_64.sh $(LLVM_X86_DIR)/bin $(SELFBUILD_DIR)/taaj-sh-host $(KERNEL_SIGN) $(KERNEL_KEY)
	@echo "sign-build-test passed"

# The same on AArch64 (selfbuild-a64-1): sign-build-aarch64.sh -
# kernel-sign built for AArch64 by llvm-aarch64's clang and ld.lld, then
# both kernels signed with a test key - its host run against make's
# (seconds), then the boot, under TCG. The disk as the PC's; the limit
# an hour, AArch64's least (selfbuild-arch.sh). Not in test64.
SIGN_BUILD_A64_LOG = $(BUILD_DIR)/aarch64/sign-build.log
.PHONY: aarch64-sign-build-host-test aarch64-sign-build-test
aarch64-sign-build-host-test: iso64 aarch64-esp cprogs-aarch64 $(KERNEL_SIGN) selfbuild-sign-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@tools/sign-build-host-test.sh $(SELFBUILD_DIR)/sign-build-aarch64.sh $(SELFBUILD_DIR)/taaj-sh-host $(KERNEL_SIGN) \
	    $(KERNEL_KEY) $(SIGN_BUILD_HOST_DIR)-aarch64
	@echo "aarch64-sign-build-host-test passed"
aarch64-sign-build-test: iso64 kernel-aarch64 aarch64-esp user-aarch64 cprogs-aarch64 tfstool-rs llvm-aarch64 $(KERNEL_SIGN) selfbuild-sign-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SIGN_BUILD_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),131072)
	@ARCH=aarch64 TFSTOOL=$(TFSTOOL_RS) tools/sign-build-test.sh $(KERNEL_A64_IMAGE) $(SIGN_BUILD_A64_LOG).disk $(SIGN_BUILD_A64_LOG) \
	    $(SELFBUILD_DIR)/sign-build-aarch64.sh $(LLVM_A64_DIR)/bin $(SELFBUILD_DIR)/taaj-sh-host $(KERNEL_SIGN) $(KERNEL_KEY)
	@echo "aarch64-sign-build-test passed"

# TheTaaJ makes its own images (selfbuild-6, J97 step 6): the EFI
# partitions by tools/esptool (TheTaaJ's FAT code, mkfs.fat and mtools'
# bytes) and the PC's ISO by tools/mkiso, both built for TheTaaJ by
# disktools64, from the loaders and the signed kernels. The script for
# TheTaaJ's sh (tools/selfbuild-image.py): build/selfbuild/image-build.sh,
# from the same lists as iso64's and aarch64-esp's recipes.
.PHONY: selfbuild-image-scripts image-build-host-test image-build-test
selfbuild-image-scripts: selfbuild-stamps
	@{ echo '== stamps'; cat $(SELFBUILD_DIR)/stamps; echo '== esp'; \
	   echo $(ESP64_IMG) $(ESP64_KIB) $(ESP_LABEL) $(addsuffix /,$(ESP_DIRS)) $(ESP64_FILES); \
	   echo $(A64_ESP_IMG) $(A64_ESP_KIB) $(ESP_LABEL) $(addsuffix /,$(ESP_DIRS)) $(A64_ESP_FILES); \
	   echo '== iso'; echo $(HYBRID64_OPTIONS) -o $(ISO64_IMG) $(ISO64_DIR); } > $(SELFBUILD_DIR)/image.spec
	@python3 -I tools/selfbuild-image.py $(SELFBUILD_DIR)/image.spec $(SELFBUILD_DIR)/image-build.sh $(SELFBUILD_DIR)/image-build.outputs
	@# AArch64's image alone (selfbuild-a64-1): its EFI partition, no ISO.
	@{ echo '== stamps'; cat $(SELFBUILD_DIR)/stamps; echo '== esp'; \
	   echo $(A64_ESP_IMG) $(A64_ESP_KIB) $(ESP_LABEL) $(addsuffix /,$(ESP_DIRS)) $(A64_ESP_FILES); \
	   echo '== iso'; } > $(SELFBUILD_DIR)/image-aarch64.spec
	@python3 -I tools/selfbuild-image.py $(SELFBUILD_DIR)/image-aarch64.spec $(SELFBUILD_DIR)/image-build-aarch64.sh \
	    $(SELFBUILD_DIR)/image-build-aarch64.outputs

# The script on the host (tools/image-build-host-test.sh): in a copy of
# the loaders and kernels make built, by TheTaaJ's sh language, with the
# host's esptool and mkiso: both EFI partitions and the ISO the same
# bytes as make's (mkfs.fat, mtools, mkiso). iso64 and aarch64-esp are
# made again first (with this commit's SOURCE_DATE_EPOCH). Host only,
# seconds once they are built.
IMAGE_BUILD_HOST_DIR = /var/tmp/taaj-image-host-test
image-build-host-test: iso64 aarch64-esp mkiso esptool selfbuild-image-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@tools/image-build-host-test.sh $(SELFBUILD_DIR)/image-build.sh $(SELFBUILD_DIR)/taaj-sh-host $(ESPTOOL) $(MKISO) \
	    $(IMAGE_BUILD_HOST_DIR)
	@echo "image-build-host-test passed"

# The boot (tools/image-build-test.sh): the host test first; then the
# same tree on a disk with esptool and mkiso for TheTaaJ (disktools64);
# TheTaaJ runs the script, and its two EFI partitions and ISO are the
# host's, byte for byte. Not in test64.
IMAGE_BUILD_LOG = $(BUILD_DIR)/image-build.log
image-build-test: iso64 aarch64-esp user64 cprogs64 tfstool-rs disktools64 mkiso esptool selfbuild-image-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	$(call make-test-disk,$(IMAGE_BUILD_LOG).disk,131072)
	@TFSTOOL=$(TFSTOOL_RS) tools/image-build-test.sh $(ISO64_IMG) $(IMAGE_BUILD_LOG).disk $(IMAGE_BUILD_LOG) \
	    $(SELFBUILD_DIR)/image-build.sh $(RUST_STD_DIR)/esptool-x86_64 $(RUST_STD_DIR)/mkiso-x86_64 \
	    $(SELFBUILD_DIR)/taaj-sh-host $(abspath $(ESPTOOL)) $(MKISO)
	@echo "image-build-test passed"

# AArch64's image (selfbuild-a64-1): image-build-aarch64.sh - its EFI
# partition alone, by esptool for AArch64 (disktools-aarch64): the host's
# run against aarch64-esp's (seconds), then the boot, under TCG. The disk
# as the PC's; the limit an hour, AArch64's least (selfbuild-arch.sh).
# Not in test64.
IMAGE_BUILD_A64_LOG = $(BUILD_DIR)/aarch64/image-build.log
.PHONY: aarch64-image-build-host-test aarch64-image-build-test
aarch64-image-build-host-test: aarch64-esp esptool selfbuild-image-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@tools/image-build-host-test.sh $(SELFBUILD_DIR)/image-build-aarch64.sh $(SELFBUILD_DIR)/taaj-sh-host $(ESPTOOL) none \
	    $(IMAGE_BUILD_HOST_DIR)-aarch64
	@echo "aarch64-image-build-host-test passed"
aarch64-image-build-test: kernel-aarch64 aarch64-esp user-aarch64 cprogs-aarch64 tfstool-rs disktools-aarch64 esptool selfbuild-image-scripts
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(IMAGE_BUILD_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),131072)
	@ARCH=aarch64 TFSTOOL=$(TFSTOOL_RS) tools/image-build-test.sh $(KERNEL_A64_IMAGE) $(IMAGE_BUILD_A64_LOG).disk $(IMAGE_BUILD_A64_LOG) \
	    $(SELFBUILD_DIR)/image-build-aarch64.sh $(RUST_STD_DIR)/esptool-aarch64 none \
	    $(SELFBUILD_DIR)/taaj-sh-host $(abspath $(ESPTOOL)) none
	@echo "aarch64-image-build-test passed"

# TheTaaJ builds itself (selfbuild-7, J97/J25 step 7; docs/design/
# self-build.md): one script for TheTaaJ's sh, the driver, that builds
# from a copy of the tree everything make builds for the PC's image and
# a test disk - crypto's C, user/'s programs, libc.a and the C programs,
# the kernel, its stripped and signed copy, the loaders, the EFI
# partition and the ISO, a test disk - by running the steps' own
# generated scripts in make's order, and gathers every product under
# out/ with make's names. Generated, not written by hand
# (tools/selfbuild-driver.py, from this Makefile's variables), so a flag
# changed here changes it. make self-build-scripts writes, in
# SELF_BUILD_SCRIPTS (what goes into the copy as build/selfbuild/
# self-build): the drivers self-build-x86_64.sh (the PC's image) and
# self-build-aarch64.sh (AArch64's: selfbuild-a64-1) and their .outputs,
# the steps' scripts for each (libc, loaders, sign, image, crypto's C for
# the place: NAME-ARCH.sh), each CPU's test disk's plan (disk/ and
# disk-aarch64/: make-disk.sh and its inputs but the programs, which the
# driver copies from its own build), the stamps, CARGO_HOME's
# config.toml (cargo-config.toml) and the path mappings tools/rustc-remap
# reads there (remap-flags).
# For a copy at SELF_BUILD_PLACE (TheTaaJ's: /var/tmp/taaj-self-build;
# its tree at PLACE/tree), Rust's sources at SELF_BUILD_RUST_SRC and
# linked by SELF_BUILD_LINKER on the PC, SELF_BUILD_A64_LINKER on
# AArch64 (TheTaaJ's own: its sysroot is "/"). The test disks are signed
# with SIGNING_KEY and the kernels with the tree's build/keys/kernel.key:
# the tests give keys made for them.
SELF_BUILD_PLACE    ?= /var/tmp/taaj-self-build
SELF_BUILD_SCRIPTS  ?= $(SELFBUILD_DIR)/self-build
SELF_BUILD_RUST_SRC ?= /lib/rustlib/src/rust
SELF_BUILD_LINKER   ?= /lib/rustlib/x86_64-unknown-taaj/bin/rust-lld
SELF_BUILD_A64_LINKER ?= /lib/rustlib/aarch64-unknown-taaj/bin/rust-lld
# Where the scripts are in the copy (the driver names them so).
SELF_BUILD_IN_TREE   = $(SELFBUILD_DIR)/self-build
# self-build-driver-spec ARCH KERNEL_OBJCOPY USER_CARGO USER_BIN USER_PROGRAMS KERNEL_CARGO KERNEL_ELF CFLAGS LDFLAGS
#                        C_BIN KERNEL_IMAGE ISO_DIR ISO_FILES DISK_DIR C_PROGRAMS
# The driver's spec for one CPU (tools/selfbuild-driver.py reads it): the
# Makefile's variables for that CPU's image, a word a line, and the
# scripts written for it (NAME-ARCH). ISO_DIR and ISO_FILES empty: no
# ISO (AArch64).
define self-build-driver-spec
	@{ echo '== arch'; echo $(1); echo '== kernel-objcopy'; printf '%s\n' $(2); \
	   echo '== stamps'; cat $(SELFBUILD_DIR)/stamps; echo '== place'; echo $(SELF_BUILD_PLACE)/tree; \
	   echo '== cargo-home'; echo $(SELF_BUILD_PLACE)/home; echo '== remap-file'; echo $(SELF_BUILD_PLACE)/home/remap-flags; \
	   echo '== user-cargo'; printf '%s\n' $(3); \
	   echo '== user-bin'; echo $(4); echo '== user-programs'; printf '%s\n' $(5); \
	   echo '== kernel-dir'; echo $(KERNEL64_DIR); echo '== kernel-cargo'; printf '%s\n' $(6); \
	   echo '== kernel-elf'; echo $(7); \
	   echo '== taaj-cflags'; printf '%s\n' $(8); echo '== taaj-ldflags'; printf '%s\n' $(9); \
	   echo '== libc'; echo $(10)/libc.a; echo '== c-bin'; echo $(10); \
	   echo '== crypto-script'; echo $(SELF_BUILD_IN_TREE)/crypto-c-$(1).sh; \
	   echo '== crypto-archive'; echo $(CRYPTO_C_DIR)/$(1)/libtaaj_audited.a; \
	   for s in libc:libc-build-$(1) sign:sign-$(1) loaders:loaders-$(1) image:image-$(1); do \
	       echo "== $${s%%:*}-script"; echo $(SELF_BUILD_IN_TREE)/$${s#*:}.sh; \
	       echo "== $${s%%:*}-outputs"; echo $(SELF_BUILD_SCRIPTS)/$${s#*:}.outputs; done; \
	   echo '== iso-dir'; $(if $(12),echo $(12);) echo '== iso-files'; $(if $(13),printf '%s\n' $(13);) \
	   echo '== kernel-image'; echo $(11); \
	   echo '== disk-dir'; echo $(SELF_BUILD_IN_TREE)/$(14); \
	   echo '== disk-programs'; printf '%s\n' $(DISK_PROGRAMS); echo '== disk-c-programs'; printf '%s\n' $(15); \
	 } > $(SELF_BUILD_SCRIPTS)/driver-$(1).spec
	@python3 -I tools/selfbuild-driver.py $(SELF_BUILD_SCRIPTS)/driver-$(1).spec $(SELF_BUILD_SCRIPTS)/self-build-$(1).sh \
	    $(SELF_BUILD_SCRIPTS)/self-build-$(1).outputs
	@echo "self-build-scripts: $(SELF_BUILD_SCRIPTS)/self-build-$(1).sh ($$(wc -l < $(SELF_BUILD_SCRIPTS)/self-build-$(1).sh) lines, $$(wc -l < $(SELF_BUILD_SCRIPTS)/self-build-$(1).outputs) products) for a copy at $(SELF_BUILD_PLACE)"
endef
.PHONY: self-build-scripts self-build-plan-test self-build-test self-build-again-test aarch64-self-build-plan-test
self-build-scripts: user64 cprogs64 user-aarch64 cprogs-aarch64 selfbuild-libc-scripts selfbuild-loader-scripts selfbuild-stamps
	@rm -rf $(SELF_BUILD_SCRIPTS) && mkdir -p $(SELF_BUILD_SCRIPTS)
	@cp $(SELFBUILD_DIR)/stamps $(SELF_BUILD_SCRIPTS)/stamps
	@for a in x86_64 aarch64; do \
	    cp $(SELFBUILD_DIR)/libc-build-$$a.sh $(SELFBUILD_DIR)/libc-build-$$a.outputs $(SELF_BUILD_SCRIPTS)/ || exit 1; done
	@# The loaders: the PC's script builds every loader, as make's iso64
	@# and the AArch64 UEFI loader (selfbuild-3); AArch64's image needs
	@# BOOTAA64.EFI alone (aarch64-esp), so its script builds only that.
	@cp $(SELFBUILD_DIR)/loaders-build-x86_64.sh $(SELF_BUILD_SCRIPTS)/loaders-x86_64.sh
	@cp $(SELFBUILD_DIR)/loaders-build-x86_64.outputs $(SELF_BUILD_SCRIPTS)/loaders-x86_64.outputs
	@{ cat $(SELFBUILD_DIR)/loaders-aarch64.spec; echo '== loaders'; echo BOOTAA64.EFI; } > $(SELF_BUILD_SCRIPTS)/loaders-aarch64.spec
	@python3 -I tools/selfbuild-loaders.py $(SELF_BUILD_SCRIPTS)/loaders-aarch64.spec $(SELF_BUILD_SCRIPTS)/loaders-aarch64.sh \
	    $(SELF_BUILD_SCRIPTS)/loaders-aarch64.outputs
	@# kernel-sign's and the images' scripts, one CPU's kernel and image
	@# each: TheTaaJ on a CPU builds that CPU's image.
	@{ echo '== taaj-cflags'; printf '%s\n' $(TAAJ_CFLAGS); echo '== taaj-ldflags'; printf '%s\n' $(TAAJ_LDFLAGS); \
	   echo '== libc'; echo $(LIBC_A); echo '== monocypher'; echo $(MONOCYPHER_DIR); \
	   echo '== kernel'; echo $(ISO64_DIR)/kernel/kernel.elf; echo '== kernel-sig'; echo $(KERNEL64_SIG); \
	   echo '== kernel-aarch64'; } > $(SELF_BUILD_SCRIPTS)/sign-x86_64.spec
	@{ echo '== taaj-cflags'; printf '%s\n' $(TAAJ_A64_CFLAGS); echo '== taaj-ldflags'; printf '%s\n' $(TAAJ_A64_LDFLAGS); \
	   echo '== libc'; echo $(C_A64_BIN)/libc.a; echo '== monocypher'; echo $(MONOCYPHER_DIR); \
	   echo '== kernel'; echo '== kernel-sig'; echo '== kernel-aarch64'; echo $(KERNEL_A64_IMAGE); } > $(SELF_BUILD_SCRIPTS)/sign-aarch64.spec
	@{ echo '== stamps'; cat $(SELFBUILD_DIR)/stamps; echo '== esp'; \
	   echo $(ESP64_IMG) $(ESP64_KIB) $(ESP_LABEL) $(addsuffix /,$(ESP_DIRS)) $(ESP64_FILES); \
	   echo '== iso'; echo $(HYBRID64_OPTIONS) -o $(ISO64_IMG) $(ISO64_DIR); } > $(SELF_BUILD_SCRIPTS)/image-x86_64.spec
	@{ echo '== stamps'; cat $(SELFBUILD_DIR)/stamps; echo '== esp'; \
	   echo $(A64_ESP_IMG) $(A64_ESP_KIB) $(ESP_LABEL) $(addsuffix /,$(ESP_DIRS)) $(A64_ESP_FILES); \
	   echo '== iso'; } > $(SELF_BUILD_SCRIPTS)/image-aarch64.spec
	@for a in x86_64 aarch64; do \
	    python3 -I tools/selfbuild-sign.py $(SELF_BUILD_SCRIPTS)/sign-$$a.spec $(SELF_BUILD_SCRIPTS)/sign-$$a.sh \
	        $(SELF_BUILD_SCRIPTS)/sign-$$a.outputs || exit 1; \
	    python3 -I tools/selfbuild-image.py $(SELF_BUILD_SCRIPTS)/image-$$a.spec $(SELF_BUILD_SCRIPTS)/image-$$a.sh \
	        $(SELF_BUILD_SCRIPTS)/image-$$a.outputs || exit 1; \
	    tools/crypto-c.sh $$a $(SELF_BUILD_PLACE)/tree $(SELF_BUILD_PLACE)/tree/$(CRYPTO_C_DIR)/$$a \
	        > $(SELF_BUILD_SCRIPTS)/crypto-c-$$a.sh || exit 1; \
	done
	@tools/self-build-config.sh $(SELF_BUILD_PLACE) $(SELF_BUILD_RUST_SRC) $(SELF_BUILD_LINKER) $(SELF_BUILD_SCRIPTS)/remap-flags \
	    $(SELF_BUILD_A64_LINKER) > $(SELF_BUILD_SCRIPTS)/cargo-config.toml
	@# The test disks' plans (make-test-disk's for the PC, aarch64-test-
	@# disk's for AArch64), their programs (and `broken`, made of primes)
	@# left for the driver to make from its own build.
	@sh tools/diskbuild-plan.sh $(SELF_BUILD_SCRIPTS)/disk $(USER_BIN) $(C_BIN) $(SIGNING_KEY) $(TEST_DISK_BLOCKS) $(PACKAGE_VERSION) \
	    "$(DISK_PROGRAMS)" "$(C_PROGRAMS)" "$(TZ_TEST_ZONES)" > /dev/null
	@sh tools/diskbuild-plan.sh $(SELF_BUILD_SCRIPTS)/disk-aarch64 $(A64_USER_BIN) $(C_A64_BIN) $(SIGNING_KEY) $(BOOT_TEST_DISK_BLOCKS) \
	    $(PACKAGE_VERSION) "$(DISK_PROGRAMS)" "$(C_A64_PROGRAMS)" "$(TZ_TEST_ZONES)" > /dev/null
	@for d in disk disk-aarch64; do rm -rf $(SELF_BUILD_SCRIPTS)/$$d/user $(SELF_BUILD_SCRIPTS)/$$d/c $(SELF_BUILD_SCRIPTS)/$$d/broken; done
	@# The drivers. The PC's user/ programs are make's list (every
	@# program cargo built in USER_BIN: user64 builds them all);
	@# AArch64's, user-aarch64's --bin list (USER_A64_BINS).
	@for f in $(USER_BIN)/*; do case $${f##*/} in *.*) ;; *) if [ -f "$$f" ] && [ -x "$$f" ]; then echo $${f##*/}; fi;; esac; done \
	    > $(SELF_BUILD_SCRIPTS)/user-programs-x86_64
	$(call self-build-driver-spec,x86_64,$(KERNEL_STRIP_FLAGS),build --release,$(USER_BIN),$$(cat $(SELF_BUILD_SCRIPTS)/user-programs-x86_64),build --release $(if $(KERNEL64_FEATURES),--features $(KERNEL64_FEATURES)),$(KERNEL64_ELF),$(TAAJ_CFLAGS),$(TAAJ_LDFLAGS),$(C_BIN),$(ISO64_DIR)/kernel/kernel.elf,$(ISO64_DIR),$(STAGE1_BIN) $(STAGE2_BIN),disk,$(C_PROGRAMS))
	$(call self-build-driver-spec,aarch64,$(KERNEL_A64_IMAGE_FLAGS),build --release --target $(USER_A64_TARGET) $(addprefix --bin ,$(USER_A64_BINS)),$(A64_USER_BIN),$(USER_A64_BINS),build --release --target $(KERNEL_A64_TARGET),$(KERNEL_A64_ELF),$(TAAJ_A64_CFLAGS),$(TAAJ_A64_LDFLAGS),$(C_A64_BIN),$(KERNEL_A64_IMAGE),,,disk-aarch64,$(C_A64_PROGRAMS))

# The driver run on the host first (tools/self-build-plan-test.sh): keys
# made for the run; make's build with them (self-build-reference: iso64,
# cprogs64, the AArch64 UEFI loader; repro-test-disk in the reproducible
# mode); the scripts for a copy at a place of the run's own under
# /var/tmp; the copy (tools/self-build-tree.sh); the driver run there by
# TheTaaJ's sh language (taaj-sh-host) with the tools TheTaaJ runs, built
# for the host - and every product in its out/ compared with make's. The
# tree must be committed (the copy is HEAD's). Host only; long (cargo
# builds user/, libc and the kernel again: about 15 minutes here).
.PHONY: self-build-reference self-build-reference-aarch64
self-build-reference: iso64 cprogs64
	@$(UEFI_LOADER_A64)
# AArch64's (selfbuild-a64-1): its Image, signed, and its EFI partition.
self-build-reference-aarch64: kernel-aarch64 aarch64-esp cprogs-aarch64
self-build-plan-test: tfstool-rs mkiso esptool rustc-remap nasm-host build-bootloader $(KERNEL_SIGN)
	@mkdir -p $(SELFBUILD_DIR)
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@$(HOST_CC) -std=c11 -O2 -Wall -Wextra -Werror $(LIBC_DIR)/programs/awk.c -o $(SELFBUILD_DIR)/taaj-awk -lm
	@MAKE=$(MAKE) SH_HOST=$(SELFBUILD_DIR)/taaj-sh-host AWK=$(SELFBUILD_DIR)/taaj-awk NASM=$(NASM_HOST_DIR)/nasm \
	    REVISION=$(BOOTLOADER_BUILD_DIR)/tools/revision/revision KERNEL_SIGN=$(KERNEL_SIGN) TFSTOOL=$(TFSTOOL_RS) \
	    PKGTOOL=$(PKGTOOL) ESPTOOL=$(ESPTOOL) MKISO=$(MKISO) RUSTC_REMAP=$(RUSTC_REMAP) HOST_LLVM=$(HOST_LLVM)/bin HOST_CC=$(HOST_CC) \
	    tools/self-build-plan-test.sh
	@echo "self-build-plan-test passed"

# The same for AArch64's image (selfbuild-a64-1): self-build-aarch64.sh
# on the host - the user/ programs for AArch64, its libc and C programs,
# its kernel and Image, signed, BOOTAA64.EFI, its EFI partition and its
# test disk - against make's kernel-aarch64, aarch64-esp, cprogs-aarch64
# and aarch64-test-disk's recipe (repro-a64-test-disk), with the same
# stamps and keys. The tools are the host's, as for the PC's: only what
# the build is for differs. Host only; about as long as make's AArch64
# build from nothing.
aarch64-self-build-plan-test: tfstool-rs mkiso esptool rustc-remap nasm-host build-bootloader $(KERNEL_SIGN)
	@mkdir -p $(SELFBUILD_DIR)
	@rustc --edition 2021 -O tools/taaj-sh-host.rs -o $(SELFBUILD_DIR)/taaj-sh-host
	@$(HOST_CC) -std=c11 -O2 -Wall -Wextra -Werror $(LIBC_DIR)/programs/awk.c -o $(SELFBUILD_DIR)/taaj-awk -lm
	@ARCH=aarch64 MAKE=$(MAKE) SH_HOST=$(SELFBUILD_DIR)/taaj-sh-host AWK=$(SELFBUILD_DIR)/taaj-awk NASM=$(NASM_HOST_DIR)/nasm \
	    REVISION=$(BOOTLOADER_BUILD_DIR)/tools/revision/revision KERNEL_SIGN=$(KERNEL_SIGN) TFSTOOL=$(TFSTOOL_RS) \
	    PKGTOOL=$(PKGTOOL) ESPTOOL=$(ESPTOOL) MKISO=$(MKISO) RUSTC_REMAP=$(RUSTC_REMAP) HOST_LLVM=$(HOST_LLVM)/bin HOST_CC=$(HOST_CC) \
	    tools/self-build-plan-test.sh
	@echo "aarch64-self-build-plan-test passed"

# The boot (tools/self-build-test.sh): TheTaaJ runs the driver. make's
# side first (tools/self-build-reference.sh: keys made for the test,
# make's build with them - so the ISO booted is make's, its loaders with
# the test key - and the scripts for TheTaaJ's place); a test disk of
# SELF_BUILD_BLOCKS with cargo, rustc and the disk tools signed in; on it the copy
# (self-build-tree.sh), Rust's library and the kernel's rlibs, TheTaaJ's
# LLVM (llvm64), nasm64, cargo64 and rustc64, and the disk tools
# (disktools64). The host takes out/ back with tfstool and compares every
# product with make's. Long - its limit is 5 hours (self-build-test.sh
# says why) - so not in test64: a night's test alone. Its run is kept in
# SELF_BUILD_LOG.run (out/ for self-build-again-test) and the keys and
# scripts in SELF_BUILD_LOG.work.
# The disk: 3 GiB. The host's run of the driver (self-build-plan-test,
# 2026-12-22, du) measured at the place: the tree 335 MB before the build
# and 1.3 GB after it (cargo's targets: user/ 273 MB, libc/ 232 MB, the
# kernel's 64 MB; build/ 162 MB; out/ 173 MB), Rust's library with the
# kernel's rlibs 169 MB, the vendored crates 21 MB. The tools add about
# 0.5 GB (clang 89 MB, lld 53 MB, llvm-ar, -objcopy and -nm, cargo,
# rustc, nasm, the disk tools, clang's headers). About 2 GB in all:
# 786432 blocks (3 GiB) leaves a third for cargo's temporary files, the
# file system's copy-on-write and a compiler that writes more on
# TheTaaJ; the file is sparse, so the host pays only what is written.
SELF_BUILD_LOG    = $(BUILD_DIR)/self-build.log
SELF_BUILD_WORK   = $(SELF_BUILD_LOG).work
SELF_BUILD_BLOCKS = 786432
SELF_BUILD_TOOLS  = tfstool-rs cargo64 llvm64 nasm64 disktools64 $(KERNEL_SIGN)
# The programs the test puts in /bin, signed into /bin/signed with the
# disk's own (k106-rest-1: a program the list does not name starts with
# no names from its manifest, and the log says so each time).
SELF_BUILD_SIGNED = cargo=$(CARGO_DIR)/cargo rustc=$(CARGO_RUSTC) \
    $(foreach t,$(DISK_TOOLS),$(notdir $(t))=$(RUST_STD_DIR)/$(notdir $(t))-x86_64)
.PHONY: self-build-disk self-build-again-disk
self-build-test: $(SELF_BUILD_TOOLS)
	@rm -rf $(SELF_BUILD_WORK)
	@MAKE=$(MAKE) KERNEL_SIGN=$(KERNEL_SIGN) PKGTOOL=$(PKGTOOL) tools/self-build-reference.sh $(SELF_BUILD_WORK) \
	    $(SELF_BUILD_PLACE) $(SELF_BUILD_RUST_SRC) $(SELF_BUILD_LINKER)
	@$(MAKE) --no-print-directory self-build-disk SIGNING_KEY=$(SELF_BUILD_WORK)/keys/signing SELF_BUILD_DISK=$(SELF_BUILD_LOG).disk
	@TFSTOOL=$(TFSTOOL_RS) tools/self-build-test.sh $(ISO64_IMG) $(SELF_BUILD_LOG).disk $(SELF_BUILD_LOG) $(SELF_BUILD_WORK) \
	    $(SELF_BUILD_WORK)/make $(LLVM_X86_DIR)/bin $(NASM_X86_DIR)/nasm $(CARGO_DIR)/cargo $(CARGO_RUSTC) $(RUST_STD_DIR)
	@echo "self-build-test passed"
self-build-disk:
	@[ -n "$(SELF_BUILD_DISK)" ] || { echo "usage: make self-build-disk SELF_BUILD_DISK=FILE SIGNING_KEY=KEY (self-build-test runs it)"; exit 2; }
	$(call make-test-disk,$(SELF_BUILD_DISK),$(SELF_BUILD_BLOCKS))
	$(call sign-disk-for,$(SELF_BUILD_DISK),$(SELF_BUILD_SIGNED))

# Step 8 (J25; tools/self-build-test.sh again): what TheTaaJ built builds
# itself. The ISO self-build-test's run made is booted with the test disk
# it made - grown to SELF_BUILD_BLOCKS, its programs (the first build's),
# cargo, rustc and the disk tools signed into its /bin/signed with the test's signing
# key - and the same driver, the same copy of the same commit, runs there;
# its out/ must be the first build's, byte for byte. A compiler that
# changed what it compiles, by being built by TheTaaJ, would show here.
# Needs self-build-test's run (SELF_BUILD_LOG.run/out) and the same HEAD.
SELF_BUILD_AGAIN_LOG = $(BUILD_DIR)/self-build-again.log
SELF_BUILD_FIRST     = $(SELF_BUILD_LOG).run/out
self-build-again-test: $(SELF_BUILD_TOOLS)
	@[ -f $(SELF_BUILD_FIRST)/$(ISO64_IMG) ] && [ -f $(SELF_BUILD_FIRST)/$(SELF_BUILD_IN_TREE)/disk/test.disk ] \
	    || { echo "FAIL: self-build-again-test needs self-build-test's run ($(SELF_BUILD_FIRST)): make self-build-test first"; exit 1; }
	@$(MAKE) --no-print-directory self-build-again-disk SIGNING_KEY=$(SELF_BUILD_WORK)/keys/signing SELF_BUILD_DISK=$(SELF_BUILD_AGAIN_LOG).disk
	@TFSTOOL=$(TFSTOOL_RS) tools/self-build-test.sh $(SELF_BUILD_FIRST)/$(ISO64_IMG) $(SELF_BUILD_AGAIN_LOG).disk $(SELF_BUILD_AGAIN_LOG) \
	    $(SELF_BUILD_WORK) $(SELF_BUILD_FIRST) $(LLVM_X86_DIR)/bin $(NASM_X86_DIR)/nasm $(CARGO_DIR)/cargo $(CARGO_RUSTC) $(RUST_STD_DIR)
	@echo "self-build-again-test passed"
self-build-again-disk:
	@[ -n "$(SELF_BUILD_DISK)" ] || { echo "usage: make self-build-again-disk SELF_BUILD_DISK=FILE SIGNING_KEY=KEY"; exit 2; }
	@rm -f $(SELF_BUILD_DISK) && cp $(SELF_BUILD_FIRST)/$(SELF_BUILD_IN_TREE)/disk/test.disk $(SELF_BUILD_DISK)
	@$(TFSTOOL_RS) grow $(SELF_BUILD_DISK) $(SELF_BUILD_BLOCKS) > /dev/null && truncate -s $$(( $(SELF_BUILD_BLOCKS) * 4096 )) $(SELF_BUILD_DISK)
	@# Its /bin/signed again, with cargo and rustc: the first build's
	@# programs, by the names make-test-disk lists them.
	@printf '%s\n' $(addprefix $(SELF_BUILD_FIRST)/$(USER_BIN)/,$(DISK_PROGRAMS)) $(addprefix $(SELF_BUILD_FIRST)/$(C_BIN)/,$(C_PROGRAMS)) \
	    > $(SELF_BUILD_DISK).tosign
	$(call sign-disk-for,$(SELF_BUILD_DISK),$(SELF_BUILD_SIGNED))

# The same two for AArch64 (selfbuild-a64-1; tools/self-build-test.sh with
# ARCH=aarch64): an AArch64 TheTaaJ, under TCG, runs self-build-aarch64.sh
# - user/'s programs for AArch64, its libc and C programs, its kernel and
# Image, signed, BOOTAA64.EFI, its EFI partition and its test disk - with
# llvm-, cargo- and rustc-aarch64 and the disk tools for AArch64
# (disktools-aarch64), every product compared with make's (make's side:
# tools/self-build-reference.sh with ARCH=aarch64, keys made for the
# test). Booted by QEMU's UEFI firmware from make's EFI partition (with
# the test key's loader and Image); step 8 from the one the first run
# made - TheTaaJ's own loader and Image. The disk: 3 GiB, as the PC's
# (the host's AArch64 run measured the tree 1.2 GB after the build -
# user/'s target 264 MB, libc/'s 229 MB, the kernel's 56 MB, build/
# 127 MB, out/ 130 MB - Rust's library with the kernel's rlibs 167 MB,
# the vendored crates 21 MB; with the tools about 1.9 GB). The limit:
# 36300 s, ten hours - the host ran the driver from nothing in 160 s,
# about two hours on AArch64 under TCG, five times that (tools/self-
# build-test.sh, selfbuild-arch.sh). Long: a night's test alone, not in
# test64.
SELF_BUILD_A64_LOG    = $(BUILD_DIR)/aarch64/self-build.log
SELF_BUILD_A64_WORK   = $(SELF_BUILD_A64_LOG).work
SELF_BUILD_A64_TOOLS  = tfstool-rs cargo-aarch64 llvm-aarch64 disktools-aarch64 $(KERNEL_SIGN)
SELF_BUILD_A64_SIGNED = cargo=$(CARGO_A64_DIR)/cargo rustc=$(RUSTC_TAAJ_A64) \
    $(foreach t,$(DISK_TOOLS),$(notdir $(t))=$(RUST_STD_DIR)/$(notdir $(t))-aarch64)
SELF_BUILD_A64_AGAIN_LOG = $(BUILD_DIR)/aarch64/self-build-again.log
SELF_BUILD_A64_FIRST     = $(SELF_BUILD_A64_LOG).run/out
.PHONY: aarch64-self-build-test aarch64-self-build-again-test aarch64-self-build-disk aarch64-self-build-again-disk
aarch64-self-build-test: $(SELF_BUILD_A64_TOOLS)
	@mkdir -p $(BUILD_DIR)/aarch64
	@rm -rf $(SELF_BUILD_A64_WORK)
	@ARCH=aarch64 MAKE=$(MAKE) KERNEL_SIGN=$(KERNEL_SIGN) PKGTOOL=$(PKGTOOL) tools/self-build-reference.sh $(SELF_BUILD_A64_WORK) \
	    $(SELF_BUILD_PLACE) $(SELF_BUILD_RUST_SRC) $(SELF_BUILD_A64_LINKER)
	@$(MAKE) --no-print-directory aarch64-self-build-disk SIGNING_KEY=$(SELF_BUILD_A64_WORK)/keys/signing \
	    SELF_BUILD_DISK=$(SELF_BUILD_A64_LOG).disk
	@ARCH=aarch64 TFSTOOL=$(TFSTOOL_RS) tools/self-build-test.sh $(A64_ESP_IMG) $(SELF_BUILD_A64_LOG).disk $(SELF_BUILD_A64_LOG) \
	    $(SELF_BUILD_A64_WORK) $(SELF_BUILD_A64_WORK)/make $(LLVM_A64_DIR)/bin none $(CARGO_A64_DIR)/cargo $(RUSTC_TAAJ_A64) $(RUST_STD_DIR)
	@echo "aarch64-self-build-test passed"
aarch64-self-build-disk:
	@[ -n "$(SELF_BUILD_DISK)" ] || { echo "usage: make aarch64-self-build-disk SELF_BUILD_DISK=FILE SIGNING_KEY=KEY (aarch64-self-build-test runs it)"; exit 2; }
	$(call make-test-disk-from,$(SELF_BUILD_DISK),$(A64_USER_BIN),$(C_A64_BIN),$(SELF_BUILD_BLOCKS))
	$(call sign-disk-for,$(SELF_BUILD_DISK),$(SELF_BUILD_A64_SIGNED))
aarch64-self-build-again-test: $(SELF_BUILD_A64_TOOLS)
	@[ -f $(SELF_BUILD_A64_FIRST)/$(A64_ESP_IMG) ] && [ -f $(SELF_BUILD_A64_FIRST)/$(SELF_BUILD_IN_TREE)/disk-aarch64/test.disk ] \
	    || { echo "FAIL: aarch64-self-build-again-test needs aarch64-self-build-test's run ($(SELF_BUILD_A64_FIRST)): make aarch64-self-build-test first"; exit 1; }
	@$(MAKE) --no-print-directory aarch64-self-build-again-disk SIGNING_KEY=$(SELF_BUILD_A64_WORK)/keys/signing \
	    SELF_BUILD_DISK=$(SELF_BUILD_A64_AGAIN_LOG).disk
	@ARCH=aarch64 TFSTOOL=$(TFSTOOL_RS) tools/self-build-test.sh $(SELF_BUILD_A64_FIRST)/$(A64_ESP_IMG) $(SELF_BUILD_A64_AGAIN_LOG).disk \
	    $(SELF_BUILD_A64_AGAIN_LOG) $(SELF_BUILD_A64_WORK) $(SELF_BUILD_A64_FIRST) $(LLVM_A64_DIR)/bin none $(CARGO_A64_DIR)/cargo \
	    $(RUSTC_TAAJ_A64) $(RUST_STD_DIR)
	@echo "aarch64-self-build-again-test passed"
aarch64-self-build-again-disk:
	@[ -n "$(SELF_BUILD_DISK)" ] || { echo "usage: make aarch64-self-build-again-disk SELF_BUILD_DISK=FILE SIGNING_KEY=KEY"; exit 2; }
	@rm -f $(SELF_BUILD_DISK) && cp $(SELF_BUILD_A64_FIRST)/$(SELF_BUILD_IN_TREE)/disk-aarch64/test.disk $(SELF_BUILD_DISK)
	@$(TFSTOOL_RS) grow $(SELF_BUILD_DISK) $(SELF_BUILD_BLOCKS) > /dev/null && truncate -s $$(( $(SELF_BUILD_BLOCKS) * 4096 )) $(SELF_BUILD_DISK)
	@# Its /bin/signed again, with cargo and rustc: the first build's
	@# programs, by the names make-test-disk lists them.
	@printf '%s\n' $(addprefix $(SELF_BUILD_A64_FIRST)/$(A64_USER_BIN)/,$(DISK_PROGRAMS)) \
	    $(addprefix $(SELF_BUILD_A64_FIRST)/$(C_A64_BIN)/,$(C_A64_PROGRAMS)) > $(SELF_BUILD_DISK).tosign
	$(call sign-disk-for,$(SELF_BUILD_DISK),$(SELF_BUILD_A64_SIGNED))

# cargo with no mirror named (cargo-curl-1, tools/cargo-nomirror-test.sh):
# a project naming a crates.io dependency, no source replacement; crates.io
# is out of reach (cargo started `with programs` has no network; by name,
# with its manifest, it has - cargo64-https-test), and cargo must say so
# and end - no panic (curl_multi_init gave NULL before).
CARGO64_NOMIRROR_LOG = $(BUILD_DIR)/cargo64-nomirror.log
cargo64-nomirror-test: iso64 cprogs64 tfstool-rs cargo64
	$(call make-test-disk,$(CARGO64_NOMIRROR_LOG).disk,32768)
	@TFSTOOL=$(TFSTOOL_RS) tools/cargo-nomirror-test.sh $(ISO64_IMG) $(CARGO64_NOMIRROR_LOG).disk $(CARGO64_NOMIRROR_LOG) $(CARGO_DIR)/cargo
	@echo "cargo64-nomirror-test passed"

# cargo for AArch64 TheTaaJ (rustc-aarch64-1), from the same release, with
# rustc for AArch64 (make rustc-aarch64) and lld for AArch64 TheTaaJ
# (make llvm-aarch64). aarch64-cargo-test is cargo64-test there, under
# TCG: hello with itoa, built, built again after an edit (incremental),
# its tests run.
.PHONY: cargo-aarch64 aarch64-cargo-test
CARGO_A64_DIR   = $(BUILD_DIR)/cargo-aarch64
CARGO_A64_LOG   = $(BUILD_DIR)/aarch64/cargo.log
CARGO_A64_LLD  ?= $(LLVM_A64_DIR)/bin/lld
# Whether the edited build must be faster there (check), or its time is
# only said (say): see the journal of rustc-aarch64-1.
CARGO_A64_SPEED ?= check
cargo-aarch64: cxx-aarch64
ifeq ($(HAVE_CC),yes)
	@nice -n 19 tools/build-cargo.sh $(CARGO_A64_DIR) aarch64
else
	@echo "FAIL: cargo for TheTaaJ needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-cargo-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs cargo-aarch64
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(CARGO_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),163840)
	$(call sign-disk-for,$(CARGO_A64_LOG).disk,cargo=$(CARGO_A64_DIR)/cargo rustc=$(RUSTC_TAAJ_A64))
	@ARCH=aarch64 SPEED=$(CARGO_A64_SPEED) TFSTOOL=$(TFSTOOL_RS) APPEND=$(A64_USER_BIN)/append \
	    STD_STAMP=$(CARGO_STD)/aarch64-unknown-taaj/libstd-stamp \
	    $(KERNEL64_DIR)/scripts/cargo-test.sh $(KERNEL_A64_IMAGE) $(CARGO_A64_LOG).disk $(CARGO_A64_LOG) \
	    $(CARGO_A64_DIR)/cargo $(RUSTC_TAAJ_A64) $(CARGO_STD)/aarch64-unknown-taaj/lib/rustlib/aarch64-unknown-taaj/lib \
	    $(CARGO_A64_LLD) $(CARGO_A64_DIR)/lib
	@echo "aarch64-cargo-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 cargo boot is not run"
endif

# A local crate mirror (cargo-mirror-1): tools/cargo-mirror.py makes a
# directory cargo reads as a local registry (an index and .crate files)
# from crates' sources; on TheTaaJ, /.cargo/config.toml makes it what
# crates.io stands for. tools/cargo-mirror-test.sh puts one on the disk
# (two crates of its own, one in four versions with a yanked one and a
# build script, and three of the release's vendored crates) and builds a
# project that only names its dependencies, with a plain `cargo build`.
# cargo-mirror-host-test is the same with the host's cargo, no boot.
.PHONY: cargo-mirror-host-test cargo64-mirror-test aarch64-cargo-mirror-test
CARGO_MIRROR_VENDOR ?= host-tools/rustc-1.100.0/vendor
cargo-mirror-host-test:
	@mkdir -p $(BUILD_DIR)
	@VENDOR_FROM=$(abspath $(CARGO_MIRROR_VENDOR)) tools/cargo-mirror-test.sh host $(BUILD_DIR)/cargo-mirror-host.log

cargo64-mirror-test: iso64 user64 cprogs64 tfstool-rs cargo64
	$(call make-test-disk,$(BUILD_DIR)/cargo64-mirror.log.disk,163840)
	@TFSTOOL=$(TFSTOOL_RS) VENDOR_FROM=$(abspath $(CARGO_MIRROR_VENDOR)) STD_STAMP=$(CARGO_STD)/x86_64-unknown-taaj/libstd-stamp \
	    tools/cargo-mirror-test.sh x86_64 $(ISO64_IMG) $(BUILD_DIR)/cargo64-mirror.log.disk $(BUILD_DIR)/cargo64-mirror.log \
	    $(CARGO_DIR)/cargo $(CARGO_RUSTC) $(CARGO_STD)/x86_64-unknown-taaj/lib/rustlib/x86_64-unknown-taaj/lib \
	    $(CARGO_LLD) $(CARGO_DIR)/lib
	@echo "cargo64-mirror-test passed"

aarch64-cargo-mirror-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs cargo-aarch64
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(BUILD_DIR)/aarch64/cargo-mirror.log.disk,$(A64_USER_BIN),$(C_A64_BIN),163840)
	@TFSTOOL=$(TFSTOOL_RS) VENDOR_FROM=$(abspath $(CARGO_MIRROR_VENDOR)) STD_STAMP=$(CARGO_STD)/aarch64-unknown-taaj/libstd-stamp \
	    tools/cargo-mirror-test.sh aarch64 $(KERNEL_A64_IMAGE) $(BUILD_DIR)/aarch64/cargo-mirror.log.disk $(BUILD_DIR)/aarch64/cargo-mirror.log \
	    $(CARGO_A64_DIR)/cargo $(RUSTC_TAAJ_A64) $(CARGO_STD)/aarch64-unknown-taaj/lib/rustlib/aarch64-unknown-taaj/lib \
	    $(CARGO_A64_LLD) $(CARGO_A64_DIR)/lib
	@echo "aarch64-cargo-mirror-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 cargo mirror boot is not run"
endif

# crates over HTTPS (k261-tls-1): cargo's curl speaks TLS 1.3 through
# TheTaaJ's own client (ports/cargo/curl-taaj-tls.c, the C library's
# taaj/tls.h), the server's certificate checked against /etc/tls.
# tools/cargo-https-test.sh serves a registry as crates.io does (a sparse
# index and .crate downloads, two host names) from this host with a test
# CA made each run, no internet; on TheTaaJ cargo, run by name (its
# manifest gives it net), fetches two crates and builds a project from
# them, and refuses a certificate for another name and one from a CA it
# was not told to trust. cargo-https-host-test: the same registry with
# the host's cargo, no boot. cargo is signed on the disk, so that the
# shell gives it its manifest's names.
# Git dependencies too (k261-rest-1): the same server serves a bare
# repository by the host's `git http-backend`; cargo fetches it through
# libgit2 and git2-curl - the same curl, TLS and roots - builds with it,
# and refuses it under another name and with another CA alone trusted.
# curl-taaj-tls-host-test: the TLS backend itself, compiled into a host
# build of the same curl over the tls crate's C names, driven through
# libcurl (21 cases: roots from CAPATH, CAINFO and a blob; 2 MiB twice on
# one connection, through a multi handle, and read 1 KiB at a time; a
# POST, also with its sends blocking; a body ended by close_notify, and
# one cut short; a wrong name, an untrusted CA, no roots, VERIFYPEER,
# VERIFYHOST or TLS 1.2 asked for - all refused). Needs cargo64's tree
# (its patched curl) and the host's cmake.
.PHONY: cargo-https-host-test cargo64-https-test aarch64-cargo-https-test curl-taaj-tls-host-test
cargo-https-host-test:
	@mkdir -p $(BUILD_DIR)
	@VENDOR_FROM=$(abspath $(CARGO_MIRROR_VENDOR)) tools/cargo-https-test.sh host $(BUILD_DIR)/cargo-https-host.log

curl-taaj-tls-host-test: crypto-c-host
	@mkdir -p $(BUILD_DIR)
	@VENDOR_FROM=$(abspath $(CARGO_MIRROR_VENDOR)) tools/curl-taaj-tls-test.sh \
	    $(CARGO_DIR)/patched/curl-sys-0.4.90+curl-8.21.0/curl $(BUILD_DIR)/curl-taaj-tls.log

CARGO64_HTTPS_LOG = $(BUILD_DIR)/cargo64-https.log
cargo64-https-test: iso64 user64 cprogs64 tfstool-rs cargo64
	$(call make-test-disk,$(CARGO64_HTTPS_LOG).disk,163840)
	$(call sign-disk-for,$(CARGO64_HTTPS_LOG).disk,cargo=$(CARGO_DIR)/cargo rustc=$(CARGO_RUSTC))
	@TFSTOOL=$(TFSTOOL_RS) VENDOR_FROM=$(abspath $(CARGO_MIRROR_VENDOR)) STD_STAMP=$(CARGO_STD)/x86_64-unknown-taaj/libstd-stamp \
	    tools/cargo-https-test.sh x86_64 $(ISO64_IMG) $(CARGO64_HTTPS_LOG).disk $(CARGO64_HTTPS_LOG) \
	    $(CARGO_DIR)/cargo $(CARGO_RUSTC) $(CARGO_STD)/x86_64-unknown-taaj/lib/rustlib/x86_64-unknown-taaj/lib \
	    $(CARGO_LLD) $(CARGO_DIR)/lib
	@echo "cargo64-https-test passed"

# The same on AArch64 TheTaaJ, under TCG (k261-arm-1): cargo-aarch64 is
# built with the same backend (tools/build-cargo.sh, the same patch).
CARGO_A64_HTTPS_LOG = $(BUILD_DIR)/aarch64/cargo-https.log
aarch64-cargo-https-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs cargo-aarch64
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(CARGO_A64_HTTPS_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),163840)
	$(call sign-disk-for,$(CARGO_A64_HTTPS_LOG).disk,cargo=$(CARGO_A64_DIR)/cargo rustc=$(RUSTC_TAAJ_A64))
	@TFSTOOL=$(TFSTOOL_RS) VENDOR_FROM=$(abspath $(CARGO_MIRROR_VENDOR)) STD_STAMP=$(CARGO_STD)/aarch64-unknown-taaj/libstd-stamp \
	    tools/cargo-https-test.sh aarch64 $(KERNEL_A64_IMAGE) $(CARGO_A64_HTTPS_LOG).disk $(CARGO_A64_HTTPS_LOG) \
	    $(CARGO_A64_DIR)/cargo $(RUSTC_TAAJ_A64) $(CARGO_STD)/aarch64-unknown-taaj/lib/rustlib/aarch64-unknown-taaj/lib \
	    $(CARGO_A64_LLD) $(CARGO_A64_DIR)/lib
	@echo "aarch64-cargo-https-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 cargo HTTPS boot is not run"
endif

# make on TheTaaJ: pdpmake builds a program with tcc there, and then
# only what each change puts out of date (journal entry 078).
MAKE64_LOG   = $(BUILD_DIR)/make64.log
MAKE_A64_LOG = $(BUILD_DIR)/aarch64/make.log
make64-test: iso64 user64 tcc64 pdpmake64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) APPEND=$(USER_BIN)/append SH=$(C_BIN)/sh $(KERNEL64_DIR)/scripts/make-test.sh x86_64 $(ISO64_IMG) $(MAKE64_LOG).disk $(MAKE64_LOG) $(TCC_X86_DIR) $(LIBC_A) $(C_BIN)/make
	@echo "make64-test passed"
else
	@echo "FAIL: make needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-make-test: kernel-aarch64 user-aarch64 tcc-aarch64 pdpmake-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) APPEND=$(A64_USER_BIN)/append SH=$(C_A64_BIN)/sh $(KERNEL64_DIR)/scripts/make-test.sh aarch64 $(KERNEL_A64_IMAGE) $(MAKE_A64_LOG).disk $(MAKE_A64_LOG) $(TCC_A64_DIR) $(C_A64_BIN)/libc.a $(C_A64_BIN)/make
	@echo "aarch64-make-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 make boot is not run"
endif

# The C library and its C programs, sh among them, built by make on
# TheTaaJ (libc/c/Makefile.taaj), then only what a change puts out of
# date; byte for byte what the host's tcc writes (journal entry 083).
LIBMAKE64_LOG   = $(BUILD_DIR)/libmake64.log
LIBMAKE_A64_LOG = $(BUILD_DIR)/aarch64/libmake.log
libmake64-test: iso64 user64 tcc64 pdpmake64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) APPEND=$(USER_BIN)/append CP=$(USER_BIN)/cp MV=$(USER_BIN)/mv SH=$(C_BIN)/sh $(KERNEL64_DIR)/scripts/libc-make-test.sh x86_64 $(ISO64_IMG) $(LIBMAKE64_LOG).disk $(LIBMAKE64_LOG) $(TCC_X86_DIR) $(LIBC_A) $(C_BIN)/make
	@echo "libmake64-test passed"
else
	@echo "FAIL: make needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-libmake-test: kernel-aarch64 user-aarch64 tcc-aarch64 pdpmake-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) APPEND=$(A64_USER_BIN)/append CP=$(A64_USER_BIN)/cp MV=$(A64_USER_BIN)/mv SH=$(C_A64_BIN)/sh $(KERNEL64_DIR)/scripts/libc-make-test.sh aarch64 $(KERNEL_A64_IMAGE) $(LIBMAKE_A64_LOG).disk $(LIBMAKE_A64_LOG) $(TCC_A64_DIR) $(C_A64_BIN)/libc.a $(C_A64_BIN)/make
	@echo "aarch64-libmake-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 libc make boot is not run"
endif

# Pipes and redirections for programs: pipes.c (next to the test
# script) checks them on TheTaaJ, and make runs recipes that use them
# (journal entry 079).
PIPE64_LOG   = $(BUILD_DIR)/pipe64.log
PIPE_A64_LOG = $(BUILD_DIR)/aarch64/pipe.log
PIPES_C      = $(KERNEL64_DIR)/scripts/pipes.c
pipe64-test: iso64 user64 pdpmake64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(PIPES_C) -o $(C_BIN)/pipes.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/pipes.o $(LIBC_A) -o $(C_BIN)/pipes
	@TFSTOOL=$(TFSTOOL_RS) CAT=$(USER_BIN)/cat SH=$(C_BIN)/sh $(KERNEL64_DIR)/scripts/pipe-test.sh x86_64 $(ISO64_IMG) $(PIPE64_LOG).disk $(PIPE64_LOG) $(C_BIN)/pipes $(C_BIN)/make
	@echo "pipe64-test passed"
else
	@echo "FAIL: the pipes test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-pipe-test: kernel-aarch64 user-aarch64 pdpmake-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(PIPES_C) -o $(C_A64_BIN)/pipes.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/pipes.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/pipes
	@TFSTOOL=$(TFSTOOL_RS) CAT=$(A64_USER_BIN)/cat SH=$(C_A64_BIN)/sh $(KERNEL64_DIR)/scripts/pipe-test.sh aarch64 $(KERNEL_A64_IMAGE) $(PIPE_A64_LOG).disk $(PIPE_A64_LOG) $(C_A64_BIN)/pipes $(C_A64_BIN)/make
	@echo "aarch64-pipe-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 pipes boot is not run"
endif

# Prepared images (K216): imaged's three answers, asked directly by
# imagedask, and posix_spawn's path end to end - a static program as
# always, one naming an interpreter it does not need started from the
# image imaged made, a program linked ahead of time with its library from
# a signed package (shlib-2), one needing a library nobody has refused.
IMAGED64_LOG   = $(BUILD_DIR)/imaged64.log
IMAGED_A64_LOG = $(BUILD_DIR)/aarch64/imaged.log

# libc.so (K216, J90, shlib-2): the C library a second time,
# position-independent, as a shared library, with libc_nonshared.a (what
# a program linked with it has of its own) - and the C programs in
# LIBC_SO_PROGRAMS linked with it, in build/c/dynamic. imaged links them
# with /system/lib/libc.so ahead of time. tools/build-libc-so.sh says how.
# codecheck (k261-macros-2) loads libunsigned.so, in no package, by its
# path with build-code; codecarry (k261-cargo-1) carries build-code, as
# cargo does, and hands it to the signed /bin/rustc alone.
LIBC_SO_PROGRAMS = chello clib dyntls dlopentest dynwait dynnice dynbig codecheck codecarry
# Test libraries for them (shlib-3): libc/programs/libNAME.c; those only
# dlopentest loads later (shlib-8), never linked with a program. libbig
# (6 MiB of constants) is dynbig's, for dynpaged-test (j29-paged-2);
# liblatetlsuse uses the program's and liblatetls's thread-locals
# (k261-macros-1); libunsigned is in no package (k261-macros-2).
export LIBC_SO_LIBRARIES = tls latedep late latetls big latetlsuse unsigned
export LIBC_SO_LATE = latedep late latetls latetlsuse unsigned
libc-shared64: libc64
ifeq ($(HAVE_CC),yes)
	@LLVM_OBJCOPY=$(LLVM_OBJCOPY) LLVM_AR=$(LLVM_AR) tools/build-libc-so.sh x86_64 $(C_BIN) "$(TAAJ_CFLAGS)" "$(LIBC_C_X86)" "$(LIBC_SO_PROGRAMS)" $(LIBC_RUST_PRIVATE)
endif
libc-shared-aarch64: cprogs-aarch64
ifeq ($(HAVE_CC),yes)
	@USER_A64_TARGET=$(USER_A64_TARGET) LLVM_OBJCOPY=$(LLVM_OBJCOPY) LLVM_AR=$(LLVM_AR) tools/build-libc-so.sh aarch64 $(C_A64_BIN) "$(TAAJ_A64_CFLAGS)" "$(LIBC_C_A64)" "$(LIBC_SO_PROGRAMS)" $(LIBC_RUST_PRIVATE)
endif

# The base libc package (K216 step 6, shlib-12; agreed with TheJat-WSL,
# their mail 302): what a dynamic program needs, signed by this tree's
# key, so any disk that has it in its package store runs one - libc.so
# at /system/lib/libc.so, where imaged links it ahead of time. It also
# holds what links one: libc_nonshared.a (a dynamic program's own start
# and the compiler's helpers) and library_note.o (the float-ABI note a
# library must carry, or imaged refuses it) - clang's driver takes both
# from <sysroot>/system/lib (ports/llvm, TaajLinker). A file has one
# owner (pkgtool's rule): no other package may carry these, and one
# that links against them says `--needs libc`.
LIBC_PKG_X86 = $(C_BIN)/libc-$(PACKAGE_VERSION).pkg
LIBC_PKG_A64 = $(C_A64_BIN)/libc-$(PACKAGE_VERSION).pkg
# libc-package DIR: the package from DIR's libc.so build.
define libc-package
	@[ -f $(1)/libc.so ] && [ -f $(1)/libc_nonshared.a ] && [ -f $(1)/pic/library_note.o ] || { echo "FAIL: no libc.so build in $(1) (make libc-shared64 or libc-shared-aarch64)" >&2; exit 1; }
	@$(PKGTOOL) pack $(1)/libc-$(PACKAGE_VERSION).pkg --key $(SIGNING_KEY).seed --name libc --version $(PACKAGE_VERSION) \
	    --summary "the C library for dynamic programs: libc.so, and what links one" --dir lib \
	    --file lib/libc.so=$(1)/libc.so --file lib/libc_nonshared.a=$(1)/libc_nonshared.a \
	    --file lib/library_note.o=$(1)/pic/library_note.o > /dev/null
endef
libc-package64: libc-shared64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call libc-package,$(C_BIN))
endif
libc-package-aarch64: libc-shared-aarch64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call libc-package,$(C_A64_BIN))
endif
# The libc-dev package (K216, libc-dev-1): what compiles and links a
# static program on TheTaaJ with clang and no flags at all - the C
# library's headers at /system/include, libc.a and the linker script
# user.ld at /system/lib, where clang's driver looks for them on
# TheTaaJ's own triple (ports/llvm, Gnu.cpp: TaajLinker,
# Generic_GCC::AddClangSystemIncludeArgs). It needs libc (the files
# beside them a dynamic program links with); no file is in both
# (pkgtool's one-owner rule: libc has lib/libc.so, libc_nonshared.a and
# library_note.o, libc-dev lib/libc.a, lib/user.ld and include/).
LIBC_DEV_PKG_X86 = $(C_BIN)/libc-dev-$(PACKAGE_VERSION).pkg
LIBC_DEV_PKG_A64 = $(C_A64_BIN)/libc-dev-$(PACKAGE_VERSION).pkg
# libc-dev-package DIR: the package from DIR's libc.a, libc/include
# (every file under it, as it is in the tree) and user/user.ld.
define libc-dev-package
	@[ -f $(1)/libc.a ] || { echo "FAIL: no $(1)/libc.a (make libc64 or cprogs-aarch64)" >&2; exit 1; }
	@$(PKGTOOL) pack $(1)/libc-dev-$(PACKAGE_VERSION).pkg --key $(SIGNING_KEY).seed --name libc-dev --version $(PACKAGE_VERSION) \
	    --summary "the C library for building programs: its headers, libc.a and user.ld" --needs libc --dir include --dir lib \
	    $$(cd $(LIBC_DIR)/include && find . -type f | LC_ALL=C sort | sed 's|^\./\(.*\)|--file include/\1=$(LIBC_DIR)/include/\1|') \
	    --file lib/libc.a=$(1)/libc.a --file lib/user.ld=user/user.ld > /dev/null
endef
libc-dev-package64: libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call libc-dev-package,$(C_BIN))
endif
libc-dev-package-aarch64: cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call libc-dev-package,$(C_A64_BIN))
endif
# put-store-package DISK PKG NAME: PKG, the package NAME, in DISK's
# package store, in use. The disk's packages/active keeps every other
# line (the run disk is the user's, rebuilt in place): only NAME's line
# is replaced, and the file of the version it named goes. The build's
# key, which signed it, is trusted there already (sign-run-disk).
define put-store-package
	@[ -f $(2) ] || { echo "FAIL: no $(2) for $(1) (make $(3)-package64 or $(3)-package-aarch64)" >&2; exit 1; }
	@$(TFSTOOL_RS) mkdir $(1) packages > /dev/null 2>&1; true
	@rm -f $(1).active && { $(TFSTOOL_RS) get $(1) packages/active > $(1).active 2> /dev/null || : > $(1).active; } \
	    && for old in $$(awk '$$1 == "$(3)" { print $$2 }' $(1).active); do $(TFSTOOL_RS) rm $(1) packages/$(3)-$$old.pkg > /dev/null 2>&1; true; done \
	    && { awk '$$1 != "$(3)"' $(1).active; echo "$(3) $(PACKAGE_VERSION)"; } > $(1).active.new
	@$(TFSTOOL_RS) rm $(1) packages/active > /dev/null 2>&1; $(TFSTOOL_RS) rm $(1) packages/$(3)-$(PACKAGE_VERSION).pkg > /dev/null 2>&1; true
	@$(TFSTOOL_RS) put $(1) packages/$(3)-$(PACKAGE_VERSION).pkg $(2) > /dev/null && $(TFSTOOL_RS) put $(1) packages/active $(1).active.new > /dev/null \
	    && rm -f $(1).active $(1).active.new
endef
# put-libc-package DISK PKG: the base libc package (shlib-12).
put-libc-package = $(call put-store-package,$(1),$(2),libc)
# put-libc-dev-package DISK PKG: the libc-dev package; the disk must
# have libc too, or the package service does not use it (needs libc).
put-libc-dev-package = $(call put-store-package,$(1),$(2),libc-dev)
# The terminfo package (term-taaj-1): the terminal's own entry, TERM=taaj,
# at /system/share/terminfo/t/taaj (ncurses' directory layout: a letter
# directory, as Debian's /usr/share/terminfo), and its source beside it at
# /system/share/terminfo/taaj.ti. The compiled file is kept in the tree
# (terminfo/t/taaj), so the disk does not depend on the host's tic;
# tools/terminfo-check.sh compiles the source again and compares, when
# the host has tic. One package for both CPUs: it holds no program.
TERMINFO_PKG = $(BUILD_DIR)/terminfo-$(PACKAGE_VERSION).pkg
terminfo-package64 terminfo-package-aarch64: tfstool-rs
	@tools/terminfo-check.sh
	@$(PKGTOOL) pack $(TERMINFO_PKG) --key $(SIGNING_KEY).seed --name terminfo --version $(PACKAGE_VERSION) \
	    --summary "the terminal's terminfo entry, taaj, compiled and its source" --dir share --dir share/terminfo --dir share/terminfo/t \
	    --file share/terminfo/t/taaj=terminfo/t/taaj --file share/terminfo/taaj.ti=terminfo/taaj.ti > /dev/null
# put-terminfo-package DISK: the terminfo package, in use on DISK.
put-terminfo-package = $(call put-store-package,$(1),$(TERMINFO_PKG),terminfo)
# The locale package (K307, i18n-1; docs/design/translation.md): the
# system's translations, /system/share/locale/LANG/LC_MESSAGES/taaj.mo,
# compiled from locale/LANG.po by tools/i18n.py (no msgfmt needed), and
# the pseudo-locale en@pseudo made from locale/taaj.pot. The only
# package that may carry the system's domain, taaj (pkg::catalogue_allowed).
# locale-check first: the .pot in step with the sources, every .po's
# placeholders the original's, German complete. One package for both
# CPUs: it holds no program.
LOCALE_DIR = $(BUILD_DIR)/locale
LOCALE_PKG = $(BUILD_DIR)/locale-$(PACKAGE_VERSION).pkg
LOCALE_LANGUAGES = de en@pseudo
locale-check:
	@python3 -I tools/i18n.py check
locale-catalogues: locale-check
	@mkdir -p $(LOCALE_DIR)
	@python3 -I tools/i18n.py pseudo locale/taaj.pot $(LOCALE_DIR)/en@pseudo.po
	@for lang in $(LOCALE_LANGUAGES); do \
	    po=locale/$$lang.po; [ -f $$po ] || po=$(LOCALE_DIR)/$$lang.po; \
	    mkdir -p $(LOCALE_DIR)/$$lang/LC_MESSAGES && python3 -I tools/i18n.py compile $$po $(LOCALE_DIR)/$$lang/LC_MESSAGES/taaj.mo || exit 1; \
	done
locale-package64 locale-package-aarch64: tfstool-rs locale-catalogues
	@$(PKGTOOL) pack $(LOCALE_PKG) --key $(SIGNING_KEY).seed --name locale --version $(PACKAGE_VERSION) \
	    --summary "the system's translations: $(LOCALE_LANGUAGES)" --dir share --dir share/locale \
	    $(foreach lang,$(LOCALE_LANGUAGES),--dir share/locale/$(lang) --dir share/locale/$(lang)/LC_MESSAGES --file share/locale/$(lang)/LC_MESSAGES/taaj.mo=$(LOCALE_DIR)/$(lang)/LC_MESSAGES/taaj.mo) > /dev/null
.PHONY: locale-check locale-catalogues locale-package64 locale-package-aarch64 i18n-host-test lang64-test
# put-locale-package DISK: the locale package, in use on DISK.
put-locale-package = $(call put-store-package,$(1),$(LOCALE_PKG),locale)
# The translations' host tests (K307): the tool's own, the catalogues
# it compiles read by intl (intl/tests/catalogues.rs), intl's reader
# and the packages' domain rule.
i18n-host-test: locale-catalogues
	@python3 -I tools/i18n.py selftest
	cd intl && INTL_CATALOGUES=$(CURDIR)/$(LOCALE_DIR) cargo test
imaged64-test: iso64 user64 cprogs64 libc-package64 tfstool-rs
	@ld.lld $(TAAJ_FIXED_LDFLAGS) $(C_BIN)/chello.o $(LIBC_A) -o $(C_BIN)/chello-fixed
	@SH=$(C_BIN)/sh IMAGEDASK=$(USER_BIN)/imagedask MAPLATE=$(USER_BIN)/maplate TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) C_DIR=$(C_BIN) LIBC_PKG=$(CURDIR)/$(LIBC_PKG_X86) BUILD_PUB=$(CURDIR)/$(SIGNING_KEY).pub $(KERNEL64_DIR)/scripts/imaged-test.sh x86_64 $(ISO64_IMG) $(IMAGED64_LOG).disk $(IMAGED64_LOG) $(C_BIN)/chello-fixed
	@echo "imaged64-test passed"

aarch64-imaged-test: kernel-aarch64 user-aarch64 cprogs-aarch64 libc-package-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@ld.lld $(TAAJ_FIXED_LDFLAGS) -z max-page-size=4096 $(TAAJ_A64_SEGMENTS) $(C_A64_BIN)/chello.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/chello-fixed
	@SH=$(C_A64_BIN)/sh IMAGEDASK=$(A64_USER_BIN)/imagedask MAPLATE=$(A64_USER_BIN)/maplate TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) C_DIR=$(C_A64_BIN) LIBC_PKG=$(CURDIR)/$(LIBC_PKG_A64) BUILD_PUB=$(CURDIR)/$(SIGNING_KEY).pub $(KERNEL64_DIR)/scripts/imaged-test.sh aarch64 $(KERNEL_A64_IMAGE) $(IMAGED_A64_LOG).disk $(IMAGED_A64_LOG) $(C_A64_BIN)/chello-fixed
	@echo "aarch64-imaged-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 imaged boot is not run"
endif

# Linked programs paged in from their files (j29-paged-2;
# scripts/dynpaged-test.sh): dynbig, linked with libbig.so (6 MiB, in a
# package of its own signed by the build's key): imaged maps the library
# paged from packages and composes the image of its pages, which are read
# only as dynbig touches them - started twice, timed; then libbig's second
# version put in use by `pkg add` while one dynbig runs from the first:
# that one keeps the old bytes, the next start has the new. packages says
# how many of the library's pages were asked for: fewer than it has. A
# test disk with the base libc package and pkg; 512 MiB of memory.
DYNPAGED64_LOG   = $(BUILD_DIR)/dynpaged64.log
DYNPAGED_A64_LOG = $(BUILD_DIR)/aarch64/dynpaged.log
.PHONY: dynpaged64-test aarch64-dynpaged-test
dynpaged64-test aarch64-dynpaged-test: TEST_LIBC_PACKAGE = yes
dynpaged64-test: iso64 user64 cprogs64 libc-package64 tfstool-rs
	$(call make-test-disk,$(DYNPAGED64_LOG).disk,$(PAGED_TEST_DISK_BLOCKS),pkg)
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) C_DIR=$(C_BIN) SIGNING=$(CURDIR)/$(SIGNING_KEY) \
	    $(KERNEL64_DIR)/scripts/dynpaged-test.sh x86_64 $(ISO64_IMG) $(DYNPAGED64_LOG).disk $(DYNPAGED64_LOG)
	@echo "dynpaged64-test passed"

aarch64-dynpaged-test: kernel-aarch64 user-aarch64 cprogs-aarch64 libc-package-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(DYNPAGED_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(PAGED_TEST_DISK_BLOCKS),pkg)
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) C_DIR=$(C_A64_BIN) SIGNING=$(CURDIR)/$(SIGNING_KEY) \
	    $(KERNEL64_DIR)/scripts/dynpaged-test.sh aarch64 $(KERNEL_A64_IMAGE) $(DYNPAGED_A64_LOG).disk $(DYNPAGED_A64_LOG)
	@echo "aarch64-dynpaged-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 dynpaged boot is not run"
endif

# imaged's restart and the libraries' upgrade (K216 step 7, shlib-13;
# scripts/imaged-restart-test.sh): imaged restarted and stopped - a
# static program never needs it, a dynamic one is refused rather than
# left waiting, and the new imaged makes every image again; libc's
# package upgraded by `pkg add` under a running dynamic program
# (dynwait), which finishes on the old pages while dchello is linked with
# the new libc.so; and the kept images let go when memory runs low
# (memuser hold), made again on demand. A test disk with the base libc
# package (TEST_LIBC_PACKAGE) and pkg; 256 MiB of memory. Not in test64
# until it has passed a night on both CPUs.
IMAGED_RESTART64_LOG   = $(BUILD_DIR)/imaged-restart64.log
IMAGED_RESTART_A64_LOG = $(BUILD_DIR)/aarch64/imaged-restart.log
.PHONY: imaged-restart64-test aarch64-imaged-restart-test
imaged-restart64-test aarch64-imaged-restart-test: TEST_LIBC_PACKAGE = yes
# 64 MiB (fs-pages-2): every program and the base libc package filled
# 32 MiB, and the next libc package (2.7 MB) was refused - "put: no free
# blocks". Still a power of two, as QEMU wants an SD card's size.
# (spawn-fast-1 found the same - 7800 of 8192 blocks used before the put,
# on stack-night-4 itself - and made it 48 MiB; stack-batch-1 took
# fs-pages-2's 64, the power of two.)
IMAGED_RESTART_DISK_BLOCKS = 16384
imaged-restart64-test: iso64 user64 cprogs64 libc-package64 tfstool-rs
	$(call make-test-disk,$(IMAGED_RESTART64_LOG).disk,$(IMAGED_RESTART_DISK_BLOCKS),pkg)
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) C_DIR=$(C_BIN) SIGNING=$(CURDIR)/$(SIGNING_KEY) LIBC_PKG=$(CURDIR)/$(LIBC_PKG_X86) \
	    $(KERNEL64_DIR)/scripts/imaged-restart-test.sh x86_64 $(ISO64_IMG) $(IMAGED_RESTART64_LOG).disk $(IMAGED_RESTART64_LOG)
	@echo "imaged-restart64-test passed"

aarch64-imaged-restart-test: kernel-aarch64 user-aarch64 cprogs-aarch64 libc-package-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(IMAGED_RESTART_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(IMAGED_RESTART_DISK_BLOCKS),pkg)
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) C_DIR=$(C_A64_BIN) SIGNING=$(CURDIR)/$(SIGNING_KEY) LIBC_PKG=$(CURDIR)/$(LIBC_PKG_A64) \
	    $(KERNEL64_DIR)/scripts/imaged-restart-test.sh aarch64 $(KERNEL_A64_IMAGE) $(IMAGED_RESTART_A64_LOG).disk $(IMAGED_RESTART_A64_LOG)
	@echo "aarch64-imaged-restart-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 imaged-restart boot is not run"
endif

# A script's & and its jobs (J84: shell-4b, sh-jobs-2): sh runs
# tools/jobs-script.sh - 20 background jobs waited for by number, wait,
# jobs, kill %1, a Ctrl+C ending a wait, jobs ending during their wait,
# nothing left behind (tools/jobs-test.sh).
JOBS64_LOG   = $(BUILD_DIR)/jobs64.log
JOBS_A64_LOG = $(BUILD_DIR)/aarch64/jobs.log
jobs64-test: iso64 user64 cprogs64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) SH=$(C_BIN)/sh CAT=$(USER_BIN)/cat FOREVER=$(USER_BIN)/forever tools/jobs-test.sh x86_64 $(ISO64_IMG) $(JOBS64_LOG).disk $(JOBS64_LOG)
	@echo "jobs64-test passed"

aarch64-jobs-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) SH=$(C_A64_BIN)/sh CAT=$(A64_USER_BIN)/cat FOREVER=$(A64_USER_BIN)/forever tools/jobs-test.sh aarch64 $(KERNEL_A64_IMAGE) $(JOBS_A64_LOG).disk $(JOBS_A64_LOG)
	@echo "aarch64-jobs-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 jobs boot is not run"
endif

# Job control's kernel half (K45): jobcheck (user/src/bin/jobcheck.rs)
# and chldstop (chldstop.c, next to the test script: SIGCHLD at a child's
# stop and continue, SIGNAL_NOCLDSTOP) in a boot, x86_64 and AArch64
# (k45-chld-1; jobcheck had been run only by hand since entry 456).
JOBCHECK64_LOG   = $(BUILD_DIR)/jobcheck64.log
JOBCHECK_A64_LOG = $(BUILD_DIR)/aarch64/jobcheck.log
CHLDSTOP_C       = $(KERNEL64_DIR)/scripts/chldstop.c
jobcheck64-test: iso64 user64 libc64 tfstool-rs
	@mkdir -p $(C_BIN)
	@clang $(TAAJ_CFLAGS) -c $(CHLDSTOP_C) -o $(C_BIN)/chldstop.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/chldstop.o $(LIBC_A) -o $(C_BIN)/chldstop
	@TFSTOOL=$(TFSTOOL_RS) JOBCHECK=$(USER_BIN)/jobcheck FOREVER=$(USER_BIN)/forever $(KERNEL64_DIR)/scripts/jobcheck-test.sh x86_64 $(ISO64_IMG) $(JOBCHECK64_LOG).disk $(JOBCHECK64_LOG) $(C_BIN)/chldstop
	@echo "jobcheck64-test passed"

aarch64-jobcheck-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(CHLDSTOP_C) -o $(C_A64_BIN)/chldstop.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/chldstop.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/chldstop
	@TFSTOOL=$(TFSTOOL_RS) JOBCHECK=$(A64_USER_BIN)/jobcheck FOREVER=$(A64_USER_BIN)/forever $(KERNEL64_DIR)/scripts/jobcheck-test.sh aarch64 $(KERNEL_A64_IMAGE) $(JOBCHECK_A64_LOG).disk $(JOBCHECK_A64_LOG) $(C_A64_BIN)/chldstop
	@echo "aarch64-jobcheck-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 job control boot is not run"
endif

# Threads in a program (journal entry 095): threads.c (next to the test
# script) checks pthreads on 4 CPUs, and that a program ends whichever
# of its threads ends it. Its _Thread_local variable is a real one
# since step B (journal entry 099): in the thread's own TLS block, found
# from the thread pointer - C++ too, since LLVM 23 (step E).
THREAD64_LOG   = $(BUILD_DIR)/thread64.log
THREAD_A64_LOG = $(BUILD_DIR)/aarch64/thread.log
THREADS_C      = $(KERNEL64_DIR)/scripts/threads.c
# wake-lost-1: wakestress.c, a parent in poll() noticing each of 3000
# children end (TheJat-WSL's mailbox 37 and 38). WAKE_CHILDREN for more.
WAKE64_LOG   = $(BUILD_DIR)/wake64.log
WAKE_C       = $(KERNEL64_DIR)/scripts/wakestress.c
WAKE_CHILDREN ?= 3000
wake64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(WAKE_C) -o $(C_BIN)/wakestress.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/wakestress.o $(LIBC_A) -o $(C_BIN)/wakestress
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/wake-test.sh x86_64 $(ISO64_IMG) $(WAKE64_LOG).disk $(WAKE64_LOG) $(C_BIN)/wakestress $(WAKE_CHILDREN)
	@echo "wake64-test passed"
else
	@echo "FAIL: the wake test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

thread64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(THREADS_C) -o $(C_BIN)/threads.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/threads.o $(LIBC_A) -o $(C_BIN)/threads
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/thread-test.sh x86_64 $(ISO64_IMG) $(THREAD64_LOG).disk $(THREAD64_LOG) $(C_BIN)/threads $(USER_BIN)/threadcheck
	@echo "thread64-test passed"
else
	@echo "FAIL: the threads test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# The threads and scheduling benchmark (MaK-WSL/sched's K67 and K95, journal
# entry 116): boots with 1, 2 and 4 CPUs and measures a switch, a futex
# hand-off, thread and program creation, wake-to-run latency, scaling and
# fairness. It checks that every measurement ran, never how fast: the
# numbers are in $(SCHEDBENCH64_LOG).summary, for the journal.
SCHEDBENCH64_LOG = $(BUILD_DIR)/schedbench64.log
SCHEDBENCH_C     = $(KERNEL64_DIR)/scripts/schedbench.c
# The IPC benchmark (K60): round trips between programs and threads,
# bulk data through messages and through shared memory, on 1 and 2 CPUs,
# on a PC and on AArch64; the numbers in build/ipcbench64.log.summary
# (scripts/ipcbench-test.sh).
IPCBENCH64_LOG = $(BUILD_DIR)/ipcbench64.log
ipcbench64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/ipcbench-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) $(IPCBENCH64_LOG).disk $(IPCBENCH64_LOG) \
	    $(USER_BIN)/ipcbench $(A64_USER_BIN)/ipcbench
	@echo "ipcbench64-test passed"
# A round trip by channel_call taken apart (K251): `trace -c` records
# while `ipcbench calls` makes them, on 1 and 2 CPUs, on a PC and on
# AArch64; each step's median in build/ipcparts64.log.summary
# (scripts/ipcparts-test.sh).
IPCPARTS64_LOG = $(BUILD_DIR)/ipcparts64.log
ipcparts64-test: iso64 user64 cprogs64 user-aarch64 cprogs-aarch64 kernel-aarch64 tfstool-rs
	$(call make-test-disk,$(IPCPARTS64_LOG).disk)
	$(call make-test-disk-from,$(IPCPARTS64_LOG).a64disk,$(A64_USER_BIN),$(C_A64_BIN))
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/ipcparts-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) $(IPCPARTS64_LOG).disk $(IPCPARTS64_LOG).a64disk \
	    $(IPCPARTS64_LOG) $(USER_BIN)/ipcbench $(A64_USER_BIN)/ipcbench
	@echo "ipcparts64-test passed"
# A thread woken onto another CPU taken apart (K252): `trace -w` records
# while `schedbench split` wakes threads onto idle and busy CPUs, on 2
# and 4 CPUs (KVM where there is one); each step's median in
# build/wakeparts64.log.summary (scripts/wakeparts-test.sh).
WAKEPARTS64_LOG = $(BUILD_DIR)/wakeparts64.log
wakeparts64-test: iso64 user64 libc64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call make-test-disk,$(WAKEPARTS64_LOG).disk)
	@clang $(TAAJ_CFLAGS) -c $(SCHEDBENCH_C) -o $(C_BIN)/schedbench.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/schedbench.o $(LIBC_A) -o $(C_BIN)/schedbench
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/wakeparts-test.sh $(ISO64_IMG) $(WAKEPARTS64_LOG).disk $(WAKEPARTS64_LOG) $(C_BIN)/schedbench
	@echo "wakeparts64-test passed"
else
	@echo "FAIL: the wake-up parts need clang and lld (sudo apt install clang lld)"; exit 1
endif

# libc-test, the musl project's suite (ports/libc-test), on TheTaaJ (J89,
# journal entry 197): every test built for it (tools/conformance.py), run
# by ctrun (tools/ctrun.c) in one boot, the results kept in
# tools/conformance-ARCH.txt - a test that passed and fails now fails
# this. The pass rate is the table it prints.
CONFORMANCE_DIR = $(BUILD_DIR)/conformance
conformance64-test: iso64 libc64 cprogs64 tfstool-rs
	@mkdir -p $(CONFORMANCE_DIR)
	@clang $(TAAJ_CFLAGS) -c tools/ctrun.c -o $(C_BIN)/ctrun.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/ctrun.o $(LIBC_A) -o $(C_BIN)/ctrun
	@CC=clang CFLAGS="$(TAAJ_CFLAGS)" LDFLAGS="$(TAAJ_LDFLAGS)" LIBC=$(LIBC_A) python3 -I tools/conformance.py build x86_64 $(CONFORMANCE_DIR)/x86_64
	@SH=$(C_BIN)/sh TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/conformance-test.sh x86_64 $(ISO64_IMG) $(CONFORMANCE_DIR)/x86_64 \
	    $(CONFORMANCE_DIR)/x86_64.log $(C_BIN)/ctrun tools/conformance-x86_64.txt
	@echo "conformance64-test passed"
aarch64-conformance-test: kernel-aarch64 cprogs-aarch64 tfstool-rs
	@mkdir -p $(CONFORMANCE_DIR)
	@clang $(TAAJ_A64_CFLAGS) -c tools/ctrun.c -o $(C_A64_BIN)/ctrun.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/ctrun.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/ctrun
	@CC=clang CFLAGS="$(TAAJ_A64_CFLAGS)" LDFLAGS="$(TAAJ_A64_LDFLAGS)" LIBC=$(C_A64_BIN)/libc.a python3 -I tools/conformance.py build aarch64 $(CONFORMANCE_DIR)/aarch64
	@SH=$(C_A64_BIN)/sh TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/conformance-test.sh aarch64 $(KERNEL_A64_IMAGE) $(CONFORMANCE_DIR)/aarch64 \
	    $(CONFORMANCE_DIR)/aarch64.log $(C_A64_BIN)/ctrun tools/conformance-aarch64.txt
	@echo "aarch64-conformance-test passed"

# The file-system benchmark (J70, journal entry 190): fsbench (small
# files, one big file, a directory of 2000 names) and the mount of a full
# volume, on 1 and 2 CPUs, on a PC and on AArch64; and the blocks each
# request writes, counted on the host. The numbers in
# build/fsbench64.log.summary (scripts/fsbench-test.sh).
FSBENCH64_LOG = $(BUILD_DIR)/fsbench64.log
fsbench64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/fsbench-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) $(FSBENCH64_LOG).disk $(FSBENCH64_LOG) \
	    $(USER_BIN)/fsbench $(A64_USER_BIN)/fsbench
	@echo "fsbench64-test passed"

# Small files beside Linux (J115, journal entry 492): fsbench's `small
# SIZE COUNT` on TheTaaJ (a PC under KVM where there is one, and AArch64
# emulated), the same steps on ext4 in a Linux guest on the same QEMU
# machine and disk, and TaajFS's own code on the host. The Linux guest
# runs where SMALLFILES_LINUX names a bzImage (on WSL, the host's own
# kernel) and SMALLFILES_MODULES its modules; without one, only TheTaaJ
# and the host. A benchmark, not in test64: it checks that every run
# finished, never how fast. The table in build/smallfiles64/summary
# (tools/smallfiles/).
SMALLFILES_LINUX   ?= $(wildcard /mnt/c/Program\ Files/WSL/tools/kernel)
SMALLFILES_MODULES ?= /usr/lib/modules/$(shell uname -r)
.PHONY: smallfiles64-test
smallfiles64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs
	@rm -rf $(BUILD_DIR)/smallfiles64
	@TFSTOOL=$(TFSTOOL_RS) TAAJ_ACCEL=$(TAAJ_ACCEL) tools/smallfiles/smallfiles-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) $(BUILD_DIR)/smallfiles64 \
	    $(USER_BIN)/fsbench $(A64_USER_BIN)/fsbench "$(SMALLFILES_LINUX)" $(SMALLFILES_MODULES)
	@echo "smallfiles64-test passed"

# A big copy (cp-big-1, journal entry 498): cp of a 16 MiB file on a PC
# (KVM where there is one), its commits counted by two files' stamps and
# its time said; the copy byte for byte the file. Its megabyte requests
# go 8 at a time and are committed together: 3 commits (the first
# write's TRUNCATE, and one for each 8 MiB), with the audit and system
# logs' in between at most 10 - it was 37. Then wc reads it through,
# timed: its reads 4 MiB a request (cp-big-2). Then cread (built for this
# test alone) reads it as C does, by fread and by read() (fread-big-1).
.PHONY: cpbig64-test
cpbig64-test: iso64 user64 cprogs64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(LIBC_DIR)/programs/cread.c -o $(C_BIN)/cread.o
	@ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/cread.o $(LIBC_A) -o $(C_BIN)/cread
	@TFSTOOL=$(TFSTOOL_RS) TAAJ_ACCEL=$(TAAJ_ACCEL) tools/cpbig/cpbig-test.sh $(ISO64_IMG) $(BUILD_DIR)/cpbig64 $(USER_BIN)/cp $(USER_BIN)/write $(USER_BIN)/wc $(C_BIN)/cread 10
	@echo "cpbig64-test passed"
else
	@echo "cpbig64-test skipped: no C compiler (clang and ld.lld)"
endif

# Attributes (J111): a file given attributes on the host (tfstool
# setattr) and at the shell (attr), on both CPUs: read back, copied by
# cp - to /tmp's memory too - kept by mv, refused where they cannot be,
# and on the disk afterwards, which checks clean.
ATTRS64_LOG = $(BUILD_DIR)/attrs64.log
attrs64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/attrs-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) $(ATTRS64_LOG).disk $(ATTRS64_LOG) \
	    $(USER_BIN) $(A64_USER_BIN)
	@echo "attrs64-test passed"

# Indexes and queries (J112): files found by their attributes, from the
# volume's indexes - made on the host and at the shell, kept through a
# copy and a move, asked again by the host - on both CPUs
# (scripts/query-test.sh).
QUERY64_LOG = $(BUILD_DIR)/query64.log
query64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/query-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) $(QUERY64_LOG).disk $(QUERY64_LOG) \
	    $(USER_BIN) $(A64_USER_BIN)
	@echo "query64-test passed"

# Live queries (J113): livecheck - a query that stays open hears files
# enter and leave it as values change and files are renamed, moved and
# removed, hears that it was not read fast enough, and ends when its index
# goes; then the volume checks on the host - on both CPUs
# (scripts/live-test.sh).
LIVE64_LOG = $(BUILD_DIR)/live64.log
live64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/live-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) $(LIVE64_LOG).disk $(LIVE64_LOG) \
	    $(USER_BIN)/livecheck $(A64_USER_BIN)/livecheck
	@echo "live64-test passed"

# Change notification (J69): watchcheck - every event a watch on a
# directory and on a file hears, and the overflow - on both CPUs
# (scripts/watch-test.sh).
WATCH64_LOG = $(BUILD_DIR)/watch64.log
watch64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/watch-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) $(WATCH64_LOG).disk $(WATCH64_LOG) \
	    $(USER_BIN)/watchcheck $(A64_USER_BIN)/watchcheck
	@echo "watch64-test passed"

# packagefs (J99): packages shown at /system, never unpacked - one put
# in use on the host and one changed after it was signed, then pkg add,
# an update, two refusals and pkg remove, each checked by pkgcheck; then
# a package's own programs started by name from /system/bin (j99-system-1:
# copies of cat - one given its package's manifest, one refused the mnt
# its manifest asks for, one that cannot take /bin's pkg) - on both CPUs
# (scripts/packages-test.sh).
PACKAGES64_LOG = $(BUILD_DIR)/packages64.log
packages64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs cprogs64 cprogs-aarch64
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/packages-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) \
	    $(PACKAGES64_LOG).disk $(PACKAGES64_LOG) $(USER_BIN)/pkg $(USER_BIN)/pkgcheck $(A64_USER_BIN)/pkg $(A64_USER_BIN)/pkgcheck \
	    $(CURDIR)/$(USER_BIN)/cat $(CURDIR)/$(A64_USER_BIN)/cat $(CURDIR)/$(C_BIN)/sh $(CURDIR)/$(C_A64_BIN)/sh
	@echo "packages64-test passed"

# The Software window (K236, appstore-1): from the keyboard, with a
# repository on the disk (/repo, made here with pkgtool and its
# details): offline, refreshed, a program's page and its permissions in
# words, installed with its need and started from the menu, updated
# (asked first, kept), removed, a tampered package refused; then a
# user's session read-only, the packages' lock hidden from it. x86_64
# (scripts/appstore-test.sh); LOG.page.ppm and LOG.updates.ppm are the
# window's screenshots.
APPSTORE64_LOG = $(BUILD_DIR)/appstore64.log
.PHONY: appstore64-test
appstore64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(APPSTORE64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),software)
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/appstore-test.sh $(ISO64_IMG) $(APPSTORE64_LOG).disk \
	    $(APPSTORE64_LOG) $(SIGNING_KEY) $(USER_BIN)
	@echo "appstore64-test passed"

# A signed repository (J101): pkg update and pkg fetch over HTTPS from
# openssl s_server on the host, and from a directory on the disk - a
# forged, a replayed, a forked and an expired index refused, a tampered
# package refused, needs fetched - on both CPUs (scripts/repo-test.sh).
REPO64_LOG = $(BUILD_DIR)/repo64.log
repo64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/repo-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) \
	    $(REPO64_LOG).disk $(REPO64_LOG) $(USER_BIN)/pkg $(A64_USER_BIN)/pkg
	@echo "repo64-test passed"

# System updates (J102): pkg update switches the whole set and keeps the
# old one, pkg rollback puts it back, pkg confirm lets it go - three
# boots of one disk, on both CPUs (scripts/update-test.sh).
UPDATE64_LOG = $(BUILD_DIR)/update64.log
update64-test: iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/update-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) \
	    $(UPDATE64_LOG).disk $(UPDATE64_LOG) $(USER_BIN)/pkg $(A64_USER_BIN)/pkg
	@echo "update64-test passed"

# The everyday tools on TheTaaJ (J47): head, tail, sort, grep, find and
# diff as their host build says (tools-check holds that to GNU's), and
# cp -r, mv with several names, rm -r - on both CPUs, each on a copy of
# its CPU's test disk (scripts/tools-test.sh).
TOOLS64_LOG = $(BUILD_DIR)/tools64.log
tools64-test: iso64 cprogs64 tfstool-rs aarch64-test-disk kernel-aarch64 tools-check
	$(call make-test-disk,$(TOOLS64_LOG).disk)
	@cp $(A64_TEST_DISK) $(TOOLS64_LOG).aarch64.disk
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/tools-test.sh $(ISO64_IMG) $(KERNEL_A64_IMAGE) \
	    $(TOOLS64_LOG).disk $(TOOLS64_LOG).aarch64.disk $(TOOLS64_LOG) $(TOOLS_HOST)
	@echo "tools64-test passed"

schedbench64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(SCHEDBENCH_C) -o $(C_BIN)/schedbench.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/schedbench.o $(LIBC_A) -o $(C_BIN)/schedbench
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/schedbench-test.sh $(ISO64_IMG) $(SCHEDBENCH64_LOG).disk $(SCHEDBENCH64_LOG) $(C_BIN)/schedbench
	@echo "schedbench64-test passed"
else
	@echo "FAIL: the scheduling benchmark needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-thread-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(THREADS_C) -o $(C_A64_BIN)/threads.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/threads.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/threads
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/thread-test.sh aarch64 $(KERNEL_A64_IMAGE) $(THREAD_A64_LOG).disk $(THREAD_A64_LOG) $(C_A64_BIN)/threads $(A64_USER_BIN)/threadcheck
	@echo "aarch64-thread-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 threads boot is not run"
endif

# A bigger machine (Era 9, R1; journal entry 096): 4 GB, reserved memory
# filled as it is touched, mmap, big stacks, a memory limit per process,
# and a TLB shootdown. bigmem.c (next to the test script) uses it all.
BIGMEM64_LOG   = $(BUILD_DIR)/bigmem64.log
BIGMEM_A64_LOG = $(BUILD_DIR)/aarch64/bigmem.log
BIGMEM_C       = $(KERNEL64_DIR)/scripts/bigmem.c
bigmem64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(BIGMEM_C) -o $(C_BIN)/bigmem.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/bigmem.o $(LIBC_A) -o $(C_BIN)/bigmem
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/bigmem-test.sh x86_64 $(ISO64_IMG) $(BIGMEM64_LOG).disk $(BIGMEM64_LOG) $(C_BIN)/bigmem $(USER_BIN)/bigobj
	@echo "bigmem64-test passed"
else
	@echo "FAIL: the bigmem test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-bigmem-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(BIGMEM_C) -o $(C_A64_BIN)/bigmem.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/bigmem.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/bigmem
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/bigmem-test.sh aarch64 $(KERNEL_A64_IMAGE) $(BIGMEM_A64_LOG).disk $(BIGMEM_A64_LOG) $(C_A64_BIN)/bigmem $(A64_USER_BIN)/bigobj
	@echo "aarch64-bigmem-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 bigmem boot is not run"
endif

# The core basics (journal entry 097): the date from the real-time
# clock, a clock finer than a tick, signals from the kernel (handlers,
# alarms, Ctrl+C, faults, children ended by them) and disk flushes.
# basics.c (next to the test script) checks them.

# The system-call fuzzer (K104): programs with no handles make random
# system calls; the kernel must take them all and still answer.
FUZZ64_LOG    = $(BUILD_DIR)/fuzz64.log
FUZZ_A64_LOG  = $(BUILD_DIR)/aarch64/fuzz.log
fuzz64-test: iso64 user64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/fuzz-test.sh x86_64 $(ISO64_IMG) $(FUZZ64_LOG).disk $(FUZZ64_LOG) $(USER_BIN)/fuzz
	@echo "fuzz64-test passed"

aarch64-fuzz-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/fuzz-test.sh aarch64 $(KERNEL_A64_IMAGE) $(FUZZ_A64_LOG).disk $(FUZZ_A64_LOG) $(A64_USER_BIN)/fuzz
	@echo "aarch64-fuzz-test passed"
else
	@echo "NOTE: aarch64-fuzz-test skipped - it needs qemu-system-aarch64"
endif

# The racing-buffers fuzzer (K249's racing half, race-1): a second
# thread rewrites the buffer a call is reading - a send's handle list, a
# composition's pieces - or takes away the page a receive is writing;
# the kernel must use only what it read once and checked. Four CPUs.
RACE64_LOG   = $(BUILD_DIR)/race64.log
RACE_A64_LOG = $(BUILD_DIR)/aarch64/race.log
race64-test: iso64 user64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/race-test.sh x86_64 $(ISO64_IMG) $(RACE64_LOG).disk $(RACE64_LOG) $(USER_BIN)/race
	@echo "race64-test passed"

aarch64-race-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/race-test.sh aarch64 $(KERNEL_A64_IMAGE) $(RACE_A64_LOG).disk $(RACE_A64_LOG) $(A64_USER_BIN)/race
	@echo "aarch64-race-test passed"
else
	@echo "NOTE: aarch64-race-test skipped - it needs qemu-system-aarch64"
endif

# Ports closed while their channels tell them they are ready
# (deadlock-1): a port whose last reference was the kernel's own, taken
# for the telling, was dropped under the channel's lock, and its Drop
# took that lock again - one CPU stopped with interrupts off, the others
# behind it (aarch64-keys-test, 2026-12-20). Four CPUs.
PORTRACE64_LOG   = $(BUILD_DIR)/portrace64.log
PORTRACE_A64_LOG = $(BUILD_DIR)/aarch64/portrace.log
portrace64-test: iso64 user64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/portrace-test.sh x86_64 $(ISO64_IMG) $(PORTRACE64_LOG).disk $(PORTRACE64_LOG) $(USER_BIN)/portrace
	@echo "portrace64-test passed"

aarch64-portrace-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/portrace-test.sh aarch64 $(KERNEL_A64_IMAGE) $(PORTRACE_A64_LOG).disk $(PORTRACE_A64_LOG) $(A64_USER_BIN)/portrace
	@echo "aarch64-portrace-test passed"
else
	@echo "NOTE: aarch64-portrace-test skipped - it needs qemu-system-aarch64"
endif

# The race step of the escape fuzzer (K248, raceescape-1): a program
# holding nothing it may use rewrites OBJECT_WAIT_FOR's list and its
# robust list while the kernel reads them, and gives the list page back
# under the call; no wait may succeed on an object it may not wait on,
# and the kernel may mark only the dying thread's own lock word. Four CPUs
# (scripts/raceescape-test.sh). The ordinary test disk, not race's own:
# raceescape is a DISK_PROGRAM, so it is signed in /bin with its empty
# manifest packaged, and it runs with exactly that - nothing - as
# keyescape does.
RACEESCAPE64_LOG   = $(BUILD_DIR)/raceescape64.log
RACEESCAPE_A64_LOG = $(BUILD_DIR)/aarch64/raceescape.log
raceescape64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(RACEESCAPE64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/raceescape-test.sh x86_64 $(ISO64_IMG) $(RACEESCAPE64_LOG).disk $(RACEESCAPE64_LOG)
	@echo "raceescape64-test passed"

aarch64-raceescape-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(RACEESCAPE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/raceescape-test.sh aarch64 $(KERNEL_A64_IMAGE) $(RACEESCAPE_A64_LOG).disk $(RACEESCAPE_A64_LOG)
	@echo "aarch64-raceescape-test passed"
else
	@echo "NOTE: aarch64-raceescape-test skipped - it needs qemu-system-aarch64"
endif

# The sandbox-escape fuzzer (K248): programs handed a few handles with
# few rights try every way past them; none may get one.
# The view-escape fuzzer (K248's file step, escape-files-1): programs
# handed only a user's view of the disk try every file request on paths
# in, out of and around the home (scripts/viewescape-test.sh). How many
# programs, rounds and the first seed: VIEWESCAPE_ARGS.
VIEWESCAPE64_LOG   = $(BUILD_DIR)/viewescape64.log
VIEWESCAPE_A64_LOG = $(BUILD_DIR)/aarch64/viewescape.log
VIEWESCAPE_ARGS   ?= 10 20 1
viewescape64-test: iso64 user64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/viewescape-test.sh x86_64 $(ISO64_IMG) $(VIEWESCAPE64_LOG).disk $(VIEWESCAPE64_LOG) $(USER_BIN)/viewescape $(VIEWESCAPE_ARGS)
	@echo "viewescape64-test passed"

aarch64-viewescape-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/viewescape-test.sh aarch64 $(KERNEL_A64_IMAGE) $(VIEWESCAPE_A64_LOG).disk $(VIEWESCAPE_A64_LOG) $(A64_USER_BIN)/viewescape $(VIEWESCAPE_ARGS)
	@echo "aarch64-viewescape-test passed"
else
	@echo "NOTE: aarch64-viewescape-test skipped - it needs qemu-system-aarch64"
endif

# The keyring-escape fuzzer (K248's keyring step, keyescape-1):
# programs handed only "keyring" send every request, on it and on the
# keys they make, attach handles and hoard keys and waits, while the
# parent checks on keyring.admin that a kept key still opens and a wait
# is still kept (scripts/keyescape-test.sh). How many programs, rounds
# and the first seed: KEYESCAPE_ARGS.
KEYESCAPE64_LOG   = $(BUILD_DIR)/keyescape64.log
KEYESCAPE_A64_LOG = $(BUILD_DIR)/aarch64/keyescape.log
KEYESCAPE_ARGS   ?= 6 20 1
keyescape64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(KEYESCAPE64_LOG).disk)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/keyescape-test.sh x86_64 $(ISO64_IMG) $(KEYESCAPE64_LOG).disk $(KEYESCAPE64_LOG) $(KEYESCAPE_ARGS)
	@echo "keyescape64-test passed"

aarch64-keyescape-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(KEYESCAPE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/keyescape-test.sh aarch64 $(KERNEL_A64_IMAGE) $(KEYESCAPE_A64_LOG).disk $(KEYESCAPE_A64_LOG) $(KEYESCAPE_ARGS)
	@echo "aarch64-keyescape-test passed"
else
	@echo "NOTE: aarch64-keyescape-test skipped - it needs qemu-system-aarch64"
endif

# The settings-escape fuzzer (K248's settings step, settingsescape-1):
# programs handed only "settings" get, list, watch and set, send any
# message up to the largest with any handles and hold as many watches as
# settingsd keeps, while the parent sets its marker on settings.change
# and reads it back (scripts/settingsescape-test.sh). How many programs,
# rounds and the first seed: SETTINGSESCAPE_ARGS.
SETTINGSESCAPE64_LOG   = $(BUILD_DIR)/settingsescape64.log
SETTINGSESCAPE_A64_LOG = $(BUILD_DIR)/aarch64/settingsescape.log
SETTINGSESCAPE_ARGS   ?= 6 20 1
settingsescape64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(SETTINGSESCAPE64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/settingsescape-test.sh x86_64 $(ISO64_IMG) $(SETTINGSESCAPE64_LOG).disk $(SETTINGSESCAPE64_LOG) $(SETTINGSESCAPE_ARGS)
	@echo "settingsescape64-test passed"

aarch64-settingsescape-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SETTINGSESCAPE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/settingsescape-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SETTINGSESCAPE_A64_LOG).disk $(SETTINGSESCAPE_A64_LOG) $(SETTINGSESCAPE_ARGS)
	@echo "aarch64-settingsescape-test passed"
else
	@echo "NOTE: aarch64-settingsescape-test skipped - it needs qemu-system-aarch64"
endif

# The window step of the escape fuzzer (K248, displayescape-1, with
# ime-credit-1), on the desktop: displayescape is typed in the terminal,
# Ctrl+Space turns the input method on into its victim and off while it
# waits, and every attempt must be refused, the window server still
# serving (scripts/displayescape-test.sh). How many random messages,
# how many ticks it waits for Ctrl+Space, and the seed:
# DISPLAYESCAPE_ARGS.
DISPLAYESCAPE64_LOG   = $(BUILD_DIR)/displayescape64.log
DISPLAYESCAPE_A64_LOG = $(BUILD_DIR)/aarch64/displayescape.log
DISPLAYESCAPE_ARGS   ?= 200 3000 1
displayescape64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(DISPLAYESCAPE64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/displayescape-test.sh x86_64 $(ISO64_IMG) $(DISPLAYESCAPE64_LOG).disk $(DISPLAYESCAPE64_LOG) $(DISPLAYESCAPE_ARGS)
	@echo "displayescape64-test passed"

aarch64-displayescape-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(DISPLAYESCAPE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/displayescape-test.sh aarch64 $(KERNEL_A64_IMAGE) $(DISPLAYESCAPE_A64_LOG).disk $(DISPLAYESCAPE_A64_LOG) $(DISPLAYESCAPE_ARGS)
	@echo "aarch64-displayescape-test passed"
else
	@echo "NOTE: aarch64-displayescape-test skipped - it needs qemu-system-aarch64"
endif

# Multicast DNS, DNS-SD and driverless printing against Linux's own
# (mdns-1, tools/mdns-test.sh): on a tap in a network namespace of this
# user's own, Avahi and CUPS's ippeveprinter - TheTaaJ resolves and
# browses Linux, prints a PDF, a JPEG and a PNG made PWG Raster (the
# bytes checked here), ignores hostile packets, and Avahi resolves and
# browses TheTaaJ once announcing is on. AVAHI_ROOT: the Ubuntu packages
# unpacked (the script says which); it fails without them. Not in
# test64; run it under the boots' lock.
MDNS64_LOG = $(BUILD_DIR)/mdns64.log
.PHONY: mdns64-test
mdns64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(MDNS64_LOG).disk,$(BOOT_TEST_DISK_BLOCKS),dns-sd print)
	@TFSTOOL=$(CURDIR)/$(TFSTOOL_RS) bash tools/mdns-test.sh $(ISO64_IMG) $(MDNS64_LOG).disk $(MDNS64_LOG)
	@echo "mdns64-test passed"

# The network-escape fuzzer (K248's network step, escape-net-1):
# programs handed only a connection with its rings, a listener and a
# socket send every message, attach handles and scribble over the rings
# while the parent keeps a connection and a socket of its own busy
# (scripts/netescape-test.sh). How many programs, rounds and the first
# seed: NETESCAPE_ARGS.
NETESCAPE64_LOG   = $(BUILD_DIR)/netescape64.log
NETESCAPE_A64_LOG = $(BUILD_DIR)/aarch64/netescape.log
NETESCAPE_ARGS   ?= 6 20 1
netescape64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(NETESCAPE64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/netescape-test.sh x86_64 $(ISO64_IMG) $(NETESCAPE64_LOG).disk $(NETESCAPE64_LOG) $(NETESCAPE_ARGS)
	@echo "netescape64-test passed"

aarch64-netescape-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(NETESCAPE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/netescape-test.sh aarch64 $(KERNEL_A64_IMAGE) $(NETESCAPE_A64_LOG).disk $(NETESCAPE_A64_LOG) $(NETESCAPE_ARGS)
	@echo "aarch64-netescape-test passed"
else
	@echo "NOTE: aarch64-netescape-test skipped - it needs qemu-system-aarch64"
endif

# How the network service empties programs' sockets (net-drain-1,
# scripts/udpdrain-test.sh): one program's UDP send rate through
# 127.0.0.1, two sockets sending in turns (neither starved), a full socket
# closed at once (its port free again soon). How many datagrams:
# UDPDRAIN_ARGS.
UDPDRAIN64_LOG   = $(BUILD_DIR)/udpdrain64.log
UDPDRAIN_A64_LOG = $(BUILD_DIR)/aarch64/udpdrain.log
UDPDRAIN_ARGS   ?= 4000
udpdrain64-test: iso64 cprogs64 tfstool-rs
	$(call make-test-disk,$(UDPDRAIN64_LOG).disk)
	@$(KERNEL64_DIR)/scripts/udpdrain-test.sh x86_64 $(ISO64_IMG) $(UDPDRAIN64_LOG).disk $(UDPDRAIN64_LOG) $(UDPDRAIN_ARGS)
	@echo "udpdrain64-test passed"

aarch64-udpdrain-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(UDPDRAIN_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/udpdrain-test.sh aarch64 $(KERNEL_A64_IMAGE) $(UDPDRAIN_A64_LOG).disk $(UDPDRAIN_A64_LOG) $(UDPDRAIN_ARGS)
	@echo "aarch64-udpdrain-test passed"
else
	@echo "NOTE: aarch64-udpdrain-test skipped - it needs qemu-system-aarch64"
endif

ESCAPE64_LOG   = $(BUILD_DIR)/escape64.log
ESCAPE_A64_LOG = $(BUILD_DIR)/aarch64/escape.log
escape64-test: iso64 user64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/escape-test.sh x86_64 $(ISO64_IMG) $(ESCAPE64_LOG).disk $(ESCAPE64_LOG) $(USER_BIN)/escape
	@echo "escape64-test passed"

aarch64-escape-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/escape-test.sh aarch64 $(KERNEL_A64_IMAGE) $(ESCAPE_A64_LOG).disk $(ESCAPE_A64_LOG) $(A64_USER_BIN)/escape
	@echo "aarch64-escape-test passed"
else
	@echo "NOTE: aarch64-escape-test skipped - it needs qemu-system-aarch64"
endif

# EINTR (eintr-1, tools/eintr-test.sh): a call that waits and a signal's
# handler, by POSIX's rule per handler - clib's interrupted_calls alone,
# clib put on a test disk (`eclib`), so a libc changed is tested with clib
# linked again and no new image.
EINTR64_LOG   = $(BUILD_DIR)/eintr64.log
EINTR_A64_LOG = $(BUILD_DIR)/aarch64/eintr.log
eintr64-test: iso64 cprogs64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) sh tools/eintr-test.sh x86_64 $(ISO64_IMG) $(EINTR64_LOG).disk $(EINTR64_LOG) $(KERNEL64_DIR)/scripts $(C_BIN)/clib
	@echo "eintr64-test passed"

aarch64-eintr-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) sh tools/eintr-test.sh aarch64 $(KERNEL_A64_IMAGE) $(EINTR_A64_LOG).disk $(EINTR_A64_LOG) $(KERNEL64_DIR)/scripts $(C_A64_BIN)/clib
	@echo "aarch64-eintr-test passed"

# What webkit-1's library ports need of the C library (libintl.h,
# creat, netinet/in.h's calls and macros, getservbyname, remove of a
# directory, strftime's %z with no zone, inttypes.h's imaxabs and
# imaxdiv, taaj/futex.h and taaj_threads_peak, SO_ACCEPTCONN with the
# named sockets' checks); random bytes that could not be had
# (random-failsafe-1: getrandom, getentropy and arc4random into a buffer
# whose last page is read-only); taaj_names_held, and a tree of its own
# holding only BOX_KEEPS's names (box-allowlist-1: CLIB_FAT=1, a FAT
# second disk and clib again as fileman, so the starter holds mnt);
# a file's times as set, on the disk and in /tmp (libc-conf-1):
# clib's ports part alone.
LIBCPORTS64_LOG   = $(BUILD_DIR)/libcports64.log
LIBCPORTS_A64_LOG = $(BUILD_DIR)/aarch64/libcports.log
libcports64-test: iso64 cprogs64 tfstool-rs
	@CLIB_FAT=1 TFSTOOL=$(TFSTOOL_RS) sh tools/clib-part-test.sh x86_64 $(ISO64_IMG) $(LIBCPORTS64_LOG).disk $(LIBCPORTS64_LOG) $(KERNEL64_DIR)/scripts $(C_BIN)/clib ports message_catalogs glib_gaps intmax_arithmetic futexes_and_thread_peak named_sockets random_failures held file_times
	@echo "libcports64-test passed"

aarch64-libcports-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
	@mkdir -p $(BUILD_DIR)/aarch64
	@CLIB_FAT=1 TFSTOOL=$(TFSTOOL_RS) sh tools/clib-part-test.sh aarch64 $(KERNEL_A64_IMAGE) $(LIBCPORTS_A64_LOG).disk $(LIBCPORTS_A64_LOG) $(KERNEL64_DIR)/scripts $(C_A64_BIN)/clib ports message_catalogs glib_gaps intmax_arithmetic futexes_and_thread_peak named_sockets random_failures held file_times
	@echo "aarch64-libcports-test passed"

# Shared memory (J59, webkit-1): clib's shared_memory and
# unnamed_shared_memory alone (tools/clib-part-test.sh) - shm_open by
# name and with SHM_ANON, memfd_create - clib linked again, no new image.
SHM64_LOG   = $(BUILD_DIR)/shm64.log
SHM_A64_LOG = $(BUILD_DIR)/aarch64/shm.log
shm64-test: iso64 cprogs64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) sh tools/clib-part-test.sh x86_64 $(ISO64_IMG) $(SHM64_LOG).disk $(SHM64_LOG) $(KERNEL64_DIR)/scripts $(C_BIN)/clib shm shared_memory shm_identity unnamed_shared_memory
	@echo "shm64-test passed"

aarch64-shm-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) sh tools/clib-part-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SHM_A64_LOG).disk $(SHM_A64_LOG) $(KERNEL64_DIR)/scripts $(C_A64_BIN)/clib shm shared_memory shm_identity unnamed_shared_memory
	@echo "aarch64-shm-test passed"

# Descriptors that travel (webkit-1, design webkit.md §10): clib's
# pass part alone (tools/clib-part-test.sh) - socket pair ends and
# memory objects handed to a child by posix_spawn.
PASS64_LOG   = $(BUILD_DIR)/pass64.log
PASS_A64_LOG = $(BUILD_DIR)/aarch64/pass.log
PASS_PARTS   = passing_spawn passing_round many_handed passing_rights passing_rights_spawn
pass64-test: iso64 cprogs64 tfstool-rs
	@TFSTOOL=$(TFSTOOL_RS) sh tools/clib-part-test.sh x86_64 $(ISO64_IMG) $(PASS64_LOG).disk $(PASS64_LOG) $(KERNEL64_DIR)/scripts $(C_BIN)/clib pass $(PASS_PARTS)
	@echo "pass64-test passed"

aarch64-pass-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) sh tools/clib-part-test.sh aarch64 $(KERNEL_A64_IMAGE) $(PASS_A64_LOG).disk $(PASS_A64_LOG) $(KERNEL64_DIR)/scripts $(C_A64_BIN)/clib pass $(PASS_PARTS)
	@echo "aarch64-pass-test passed"

BASICS64_LOG   = $(BUILD_DIR)/basics64.log
BASICS_A64_LOG = $(BUILD_DIR)/aarch64/basics.log
BASICS_C       = $(KERNEL64_DIR)/scripts/basics.c
basics64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(BASICS_C) -o $(C_BIN)/basics.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/basics.o $(LIBC_A) -o $(C_BIN)/basics
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/basics-test.sh x86_64 $(ISO64_IMG) $(BASICS64_LOG).disk $(BASICS64_LOG) $(C_BIN)/basics
	@echo "basics64-test passed"
else
	@echo "FAIL: the basics test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-basics-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(BASICS_C) -o $(C_A64_BIN)/basics.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/basics.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/basics
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/basics-test.sh aarch64 $(KERNEL_A64_IMAGE) $(BASICS_A64_LOG).disk $(BASICS_A64_LOG) $(C_A64_BIN)/basics
	@echo "aarch64-basics-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 basics boot is not run"
endif

# Std's ground, part 1 (The-Jat's step B, journal entry 099): random
# numbers from the kernel (getrandom), real thread-local storage, signal
# stacks (sigaltstack, a stack overflow caught) and SIGCHLD with waitid.
# ground.c (next to the test script) checks them; the test boots twice,
# the second time on a CPU with a random instruction (-cpu max).
GROUND64_LOG   = $(BUILD_DIR)/ground64.log
GROUND_A64_LOG = $(BUILD_DIR)/aarch64/ground.log
GROUND_C       = $(KERNEL64_DIR)/scripts/ground.c
# The vector registers kept per thread (sched-6, XSAVE): vector.c on
# QEMU's usual CPU (fxsave, no AVX) and on -cpu max (xsave, AVX): every
# YMM register kept across switches, and across signal handlers that use
# AVX (vector-test.sh). x86_64 only: AArch64's switch saves all 32 q
# registers already.
VECTOR64_LOG = $(BUILD_DIR)/vector64.log
VECTOR_C     = $(KERNEL64_DIR)/scripts/vector.c
vector64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(VECTOR_C) -o $(C_BIN)/vector.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/vector.o $(LIBC_A) -o $(C_BIN)/vector
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/vector-test.sh $(ISO64_IMG) $(VECTOR64_LOG).disk $(VECTOR64_LOG) $(C_BIN)/vector
	@echo "vector64-test passed"
else
	@echo "FAIL: the vector test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# No stale translation outlives a page given back while its process was
# off a CPU (K252, k252-rest-1; K71's tags): tlbstress.c, six processes
# of a mapper and three readers on 4 CPUs (tlbstress-test.sh). Meant for
# a CPU model with PCIDs: `TAAJ_ACCEL=kvm TAAJ_CPU=host make tlbstress64-test`.
# TLBSTRESS_OPTIONS: the kernel's command line for it (`pcid=off`, K252),
# given by a menu on a copy of the ISO, as cpuoff64-test does.
TLBSTRESS64_LOG = $(BUILD_DIR)/tlbstress64.log
TLBSTRESS64_DIR = $(BUILD_DIR)/tlbstress64
TLBSTRESS_C     = $(KERNEL64_DIR)/scripts/tlbstress.c
TLBSTRESS_OPTIONS ?=
tlbstress64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(TLBSTRESS_C) -o $(C_BIN)/tlbstress.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/tlbstress.o $(LIBC_A) -o $(C_BIN)/tlbstress
ifeq ($(TLBSTRESS_OPTIONS),)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/tlbstress-test.sh $(ISO64_IMG) $(TLBSTRESS64_LOG).disk $(TLBSTRESS64_LOG) $(C_BIN)/tlbstress
else
	@rm -rf $(TLBSTRESS64_DIR) && mkdir -p $(TLBSTRESS64_DIR)/iso && cp -r $(ISO64_DIR)/. $(TLBSTRESS64_DIR)/iso/
	@printf '# tlbstress64-test\ntimeout 0\nentry TheTaaJ | \\kernel\\kernel.elf | $(TLBSTRESS_OPTIONS)\n' > $(TLBSTRESS64_DIR)/menu.cfg
	@cp $(TLBSTRESS64_DIR)/menu.cfg $(TLBSTRESS64_DIR)/iso/kernel/menu.cfg
	@TZ=UTC0 mcopy -o -i $(TLBSTRESS64_DIR)/iso/efiboot.img $(TLBSTRESS64_DIR)/menu.cfg ::/kernel/menu.cfg
	@$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img --append 2 0xef $(TLBSTRESS64_DIR)/iso/efiboot.img -o $(TLBSTRESS64_DIR)/tlbstress.iso $(TLBSTRESS64_DIR)/iso > /dev/null
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/tlbstress-test.sh $(TLBSTRESS64_DIR)/tlbstress.iso $(TLBSTRESS64_LOG).disk $(TLBSTRESS64_LOG) $(C_BIN)/tlbstress
	@rm -rf $(TLBSTRESS64_DIR)
endif
	@echo "tlbstress64-test passed"
else
	@echo "FAIL: the TLB stress needs clang and lld (sudo apt install clang lld)"; exit 1
endif

ground64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(GROUND_C) -o $(C_BIN)/ground.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/ground.o $(LIBC_A) -o $(C_BIN)/ground
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/ground-test.sh x86_64 $(ISO64_IMG) $(GROUND64_LOG).disk $(GROUND64_LOG) $(C_BIN)/ground
	@echo "ground64-test passed"
else
	@echo "FAIL: the ground test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-ground-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(GROUND_C) -o $(C_A64_BIN)/ground.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/ground.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/ground
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/ground-test.sh aarch64 $(KERNEL_A64_IMAGE) $(GROUND_A64_LOG).disk $(GROUND_A64_LOG) $(C_A64_BIN)/ground
	@echo "aarch64-ground-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 ground boot is not run"
endif

# zlib 1.3.2 (ports/zlib, journal entry 100): the compression library
# rustc and much else is built with - here as build/c/libz.a, for each
# CPU, compiled as the C library's own C is. The library's
# configure would set Z_HAVE_UNISTD_H; it is said here instead, and a
# program using zlib.h is compiled with the same (ZLIB_CFLAGS), so that
# both agree on what zconf.h declares. On a disk (J56), tools/put-zlib.sh
# installs it as configure would - /lib/libz.a, /include/zlib.h and a
# zconf.h that says it itself - for programs compiled on TheTaaJ with
# -lz (tcc64-test and aarch64-tcc-test compile one there).
ZLIB_PARTS  = adler32 compress crc32 deflate gzclose gzlib gzread gzwrite infback inffast inflate inftrees trees uncompr zutil
# A port's objects are skipped when newer than their source, so a change
# of flags alone (aslr-c-1's -fPIE) never rebuilt them: an older tree
# kept non-PIE zlib objects and every program linking libz.a failed
# ("relocation R_X86_64_32S ... recompile with -fPIC", TheJat-WSL's mail
# 219; zlib-flags-1). So the flags of the last build are kept in a file
# ($(file) writes them exactly, quotes and all), and the objects are
# deleted when they differ. The file is in $(BUILD_DIR) itself: make
# expands the whole recipe, $(file) included, before its first line (the
# mkdir) runs, and only $(BUILD_DIR) is sure to exist by then.
# $(call objects-follow-flags,FLAGS-FILE,OBJECTS)
objects-follow-flags = if cmp -s $(1).new $(1); then rm -f $(1).new; else rm -f $(2); mv -f $(1).new $(1); fi
ZLIB_CFLAGS = -DZ_HAVE_UNISTD_H -I ports/zlib
zlib64: libc64
ifeq ($(HAVE_CC),yes)
	@mkdir -p $(C_BIN)/zlib
	$(file >$(BUILD_DIR)/zlib-x86_64.flags.new,$(TAAJ_CFLAGS) $(ZLIB_CFLAGS))
	@$(call objects-follow-flags,$(BUILD_DIR)/zlib-x86_64.flags,$(C_BIN)/zlib/*.o)
	@for part in $(ZLIB_PARTS); do \
	    [ $(C_BIN)/zlib/$$part.o -nt ports/zlib/$$part.c ] && continue; \
	    echo "  CC      ports/zlib/$$part.c"; \
	    clang $(TAAJ_CFLAGS) $(ZLIB_CFLAGS) -c ports/zlib/$$part.c -o $(C_BIN)/zlib/$$part.o || exit 1; \
	done
	@rm -f $(C_BIN)/libz.a && $(LLVM_AR) rcs $(C_BIN)/libz.a $(addprefix $(C_BIN)/zlib/,$(addsuffix .o,$(ZLIB_PARTS)))
endif

zlib-aarch64: user-aarch64
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(C_A64_BIN)/zlib
	$(file >$(BUILD_DIR)/zlib-aarch64.flags.new,$(TAAJ_A64_CFLAGS) $(ZLIB_CFLAGS))
	@$(call objects-follow-flags,$(BUILD_DIR)/zlib-aarch64.flags,$(C_A64_BIN)/zlib/*.o)
	@for part in $(ZLIB_PARTS); do \
	    [ $(C_A64_BIN)/zlib/$$part.o -nt ports/zlib/$$part.c ] && continue; \
	    echo "  CC      ports/zlib/$$part.c (AArch64)"; \
	    clang $(TAAJ_A64_CFLAGS) $(ZLIB_CFLAGS) -c ports/zlib/$$part.c -o $(C_A64_BIN)/zlib/$$part.o || exit 1; \
	done
	@rm -f $(C_A64_BIN)/libz.a && $(LLVM_AR) rcs $(C_A64_BIN)/libz.a $(addprefix $(C_A64_BIN)/zlib/,$(addsuffix .o,$(ZLIB_PARTS)))
endif

# Std's ground, part 2 (The-Jat's step C, journal entry 100): the C
# library calls std and rustc ask for - poll and select, dl_iterate_phdr
# and getauxval, dlfcn's stubs, the pthread attributes with
# pthread_getattr_np, the exec family with a PATH search, descriptors 3
# and up through spawn and exec, argv[0] - and zlib. ground2.c checks
# them all in one boot.
GROUND2_LOG     = $(BUILD_DIR)/ground2-64.log
GROUND2_A64_LOG = $(BUILD_DIR)/aarch64/ground2.log
GROUND2_C       = $(KERNEL64_DIR)/scripts/ground2.c
ground2-64-test: iso64 user64 libc64 zlib64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) $(ZLIB_CFLAGS) -c $(GROUND2_C) -o $(C_BIN)/ground2.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/ground2.o $(C_BIN)/libz.a $(LIBC_A) -o $(C_BIN)/ground2
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/ground2-test.sh x86_64 $(ISO64_IMG) $(GROUND2_LOG).disk $(GROUND2_LOG) $(C_BIN)/ground2
	@echo "ground2-64-test passed"
else
	@echo "FAIL: the ground2 test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-ground2-test: kernel-aarch64 user-aarch64 zlib-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) $(ZLIB_CFLAGS) -c $(GROUND2_C) -o $(C_A64_BIN)/ground2.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/ground2.o $(C_A64_BIN)/libz.a $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/ground2
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/ground2-test.sh aarch64 $(KERNEL_A64_IMAGE) $(GROUND2_A64_LOG).disk $(GROUND2_A64_LOG) $(C_A64_BIN)/ground2
	@echo "aarch64-ground2-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 ground2 boot is not run"
endif

# Open files as handles (J60, J61, journal entry 115): open gives a
# channel to the file itself, so a descriptor follows its file through a
# rename, keeps it after a removal or a replacing rename, and is handed
# to a child as the file. handles.c checks it in one boot.
HANDLES_LOG     = $(BUILD_DIR)/handles-64.log
HANDLES_A64_LOG = $(BUILD_DIR)/aarch64/handles.log
HANDLES_C       = $(KERNEL64_DIR)/scripts/handles.c
# A namespace per process (J62, journal entry 118): taaj_mount, and the
# mounts handed to a child. namespace.c runs in the same boot.
NAMESPACE_C     = $(KERNEL64_DIR)/scripts/namespace.c
# Names from a directory descriptor (J63, journal entry 120): the *at
# calls, and a child in a tree of its own. at.c runs in the same boot.
AT_C            = $(KERNEL64_DIR)/scripts/at.c
# /tmp in memory (J64, journal entry 126): tmp.c, as the program
# tmptest (a program called tmp would be under the /tmp mount).
TMP_C           = $(KERNEL64_DIR)/scripts/tmp.c
# /dev (J65, journal entry 127): dev.c, as the program devtest.
DEV_C           = $(KERNEL64_DIR)/scripts/dev.c
# /proc (J66, journal entry 188): proc.c, as the program proctest.
PROC_C          = $(KERNEL64_DIR)/scripts/proc.c
handles64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(HANDLES_C) -o $(C_BIN)/handles.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/handles.o $(LIBC_A) -o $(C_BIN)/handles
	@clang $(TAAJ_CFLAGS) -c $(NAMESPACE_C) -o $(C_BIN)/namespace.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/namespace.o $(LIBC_A) -o $(C_BIN)/namespace
	@clang $(TAAJ_CFLAGS) -c $(AT_C) -o $(C_BIN)/at.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/at.o $(LIBC_A) -o $(C_BIN)/at
	@clang $(TAAJ_CFLAGS) -c $(TMP_C) -o $(C_BIN)/tmptest.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/tmptest.o $(LIBC_A) -o $(C_BIN)/tmptest
	@clang $(TAAJ_CFLAGS) -c $(DEV_C) -o $(C_BIN)/devtest.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/devtest.o $(LIBC_A) -o $(C_BIN)/devtest
	@clang $(TAAJ_CFLAGS) -c $(PROC_C) -o $(C_BIN)/proctest.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/proctest.o $(LIBC_A) -o $(C_BIN)/proctest
	@TFSTOOL=$(TFSTOOL_RS) CAT=$(USER_BIN)/cat $(KERNEL64_DIR)/scripts/handles-test.sh x86_64 $(ISO64_IMG) $(HANDLES_LOG).disk $(HANDLES_LOG) $(C_BIN)/handles $(C_BIN)/namespace $(C_BIN)/at $(C_BIN)/tmptest $(C_BIN)/devtest $(C_BIN)/proctest
	@echo "handles64-test passed"
else
	@echo "FAIL: the handles test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-handles-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(HANDLES_C) -o $(C_A64_BIN)/handles.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/handles.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/handles
	@clang $(TAAJ_A64_CFLAGS) -c $(NAMESPACE_C) -o $(C_A64_BIN)/namespace.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/namespace.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/namespace
	@clang $(TAAJ_A64_CFLAGS) -c $(AT_C) -o $(C_A64_BIN)/at.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/at.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/at
	@clang $(TAAJ_A64_CFLAGS) -c $(TMP_C) -o $(C_A64_BIN)/tmptest.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/tmptest.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/tmptest
	@clang $(TAAJ_A64_CFLAGS) -c $(DEV_C) -o $(C_A64_BIN)/devtest.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/devtest.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/devtest
	@clang $(TAAJ_A64_CFLAGS) -c $(PROC_C) -o $(C_A64_BIN)/proctest.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/proctest.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/proctest
	@TFSTOOL=$(TFSTOOL_RS) CAT=$(A64_USER_BIN)/cat $(KERNEL64_DIR)/scripts/handles-test.sh aarch64 $(KERNEL_A64_IMAGE) $(HANDLES_A64_LOG).disk $(HANDLES_A64_LOG) $(C_A64_BIN)/handles $(C_A64_BIN)/namespace $(C_A64_BIN)/at $(C_A64_BIN)/tmptest $(C_A64_BIN)/devtest $(C_A64_BIN)/proctest
	@echo "aarch64-handles-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 handles boot is not run"
endif

# TaajFS version 6 (The-Jat's step D, journal entry 101): file times,
# a volume and a file over 256 MiB, a rename that replaces, programs in
# /bin. times.c checks them in one boot on a 320 MiB disk; the host's
# tool then reads what TheTaaJ wrote and writes a file of its own.
TIMES_LOG     = $(BUILD_DIR)/times-64.log
TIMES_A64_LOG = $(BUILD_DIR)/aarch64/times.log
TIMES_C       = $(KERNEL64_DIR)/scripts/times.c
times64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(TIMES_C) -o $(C_BIN)/times.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/times.o $(LIBC_A) -o $(C_BIN)/times
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/times-test.sh x86_64 $(ISO64_IMG) $(TIMES_LOG).disk $(TIMES_LOG) $(C_BIN)/times $(USER_BIN)/ls
	@echo "times64-test passed"
else
	@echo "FAIL: the times test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-times-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(TIMES_C) -o $(C_A64_BIN)/times.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/times.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/times
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/times-test.sh aarch64 $(KERNEL_A64_IMAGE) $(TIMES_A64_LOG).disk $(TIMES_A64_LOG) $(C_A64_BIN)/times $(A64_USER_BIN)/ls
	@echo "aarch64-times-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 times boot is not run"
endif

# Memory for big programs, part 1 (The-Jat's step G, journal entry
# 102): mprotect and PROT_NONE really changing what pages allow,
# madvise(MADV_DONTNEED) and munmap of part of a mapping giving memory
# back, the heap giving freed memory back, and system calls racing a
# thread that takes their buffer away. pages.c checks them in one boot.
PAGES_LOG     = $(BUILD_DIR)/pages-64.log
PAGES_A64_LOG = $(BUILD_DIR)/aarch64/pages.log
PAGES_C       = $(KERNEL64_DIR)/scripts/pages.c
pages64-test: iso64 user64 libc64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@clang $(TAAJ_CFLAGS) -c $(PAGES_C) -o $(C_BIN)/pages.o && ld.lld $(TAAJ_LDFLAGS) $(C_BIN)/pages.o $(LIBC_A) -o $(C_BIN)/pages
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/pages-test.sh x86_64 $(ISO64_IMG) $(PAGES_LOG).disk $(PAGES_LOG) $(C_BIN)/pages
	@echo "pages64-test passed"
else
	@echo "FAIL: the pages test needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# top, trace and profile on AArch64 too (K168) - here, below HAVE_A64,
# which `ifeq` reads as the Makefile is read.
TOP_A64_LOG = $(BUILD_DIR)/aarch64/top.log
aarch64-top-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(TOP_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/top-test.sh aarch64 $(KERNEL_A64_IMAGE) $(TOP_A64_LOG).disk $(TOP_A64_LOG)
	@echo "aarch64-top-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

SYSINFO_A64_LOG = $(BUILD_DIR)/aarch64/sysinfo.log
aarch64-sysinfo-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SYSINFO_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/sysinfo-test.sh aarch64 $(KERNEL_A64_IMAGE) $(SYSINFO_A64_LOG).disk $(SYSINFO_A64_LOG)
	@echo "aarch64-sysinfo-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

TRACE_A64_LOG = $(BUILD_DIR)/aarch64/trace.log
aarch64-trace-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(TRACE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/trace-test.sh aarch64 $(KERNEL_A64_IMAGE) $(TRACE_A64_LOG).disk $(TRACE_A64_LOG)
	@echo "aarch64-trace-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

PROFILE_A64_LOG = $(BUILD_DIR)/aarch64/profile.log
aarch64-profile-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(PROFILE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/profile-test.sh aarch64 $(KERNEL_A64_IMAGE) $(PROFILE_A64_LOG).disk $(PROFILE_A64_LOG)
	@echo "aarch64-profile-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

LOG_A64_LOG = $(BUILD_DIR)/aarch64/log.log
aarch64-log-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(LOG_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@$(KERNEL64_DIR)/scripts/log-test.sh aarch64 $(KERNEL_A64_IMAGE) $(LOG_A64_LOG).disk $(LOG_A64_LOG)
	@echo "aarch64-log-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# K168: the same test on AArch64 - the script unchanged, booted through
# tools/on-aarch64.sh (qemu-boot.sh's interface on aarch64-boot.sh).
LOGSPACE_A64_LOG = $(BUILD_DIR)/aarch64/logspace.log
aarch64-logspace-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(LOGSPACE_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-logspace logspace-test.sh $(KERNEL_A64_IMAGE) $(LOGSPACE_A64_LOG).disk $(LOGSPACE_A64_LOG)
	@echo "aarch64-logspace-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# K168: the same test on AArch64 - the script unchanged, booted through
# tools/on-aarch64.sh (qemu-boot.sh's interface on aarch64-boot.sh).
USERS_A64_LOG = $(BUILD_DIR)/aarch64/users.log
aarch64-users-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(USERS_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-users users-test.sh $(KERNEL_A64_IMAGE) $(USERS_A64_LOG).disk $(USERS_A64_LOG)
	@echo "aarch64-users-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# K168 (k168-2): more of the PC's tests on AArch64, each script
# unchanged and booted through tools/on-aarch64.sh; the C program a test
# puts on its disk built with AArch64's libc. docs/tier1-tests.md says
# which pass and are in test64.
# aarch64-screenoff-test (k168-3): the machine is given a screen
# (ramfb) and a virtio keyboard, as run-aarch64-screen has - without
# them the display never starts ("[screen] none: QEMU has no ramfb
# device") and never says its screen-off time; SCREEN=1 has
# aarch64-boot.sh type the steps on that keyboard (qmp-type.py).
SCREENOFF_A64_LOG = $(BUILD_DIR)/aarch64/screenoff.log
aarch64-screenoff-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SCREENOFF_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@SCREEN=1 QEMU_ARGS="-device ramfb -device virtio-keyboard-device" sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-screenoff screenoff-test.sh $(KERNEL_A64_IMAGE) $(SCREENOFF_A64_LOG).disk $(SCREENOFF_A64_LOG)
	@echo "aarch64-screenoff-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

WAKEPARTS_A64_LOG = $(BUILD_DIR)/aarch64/wakeparts.log
aarch64-wakeparts-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(WAKEPARTS_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@clang $(TAAJ_A64_CFLAGS) -c $(SCHEDBENCH_C) -o $(C_A64_BIN)/schedbench.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/schedbench.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/schedbench
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-wakeparts wakeparts-test.sh $(KERNEL_A64_IMAGE) $(WAKEPARTS_A64_LOG).disk $(WAKEPARTS_A64_LOG) $(C_A64_BIN)/schedbench
	@echo "aarch64-wakeparts-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy or clang not found: the AArch64 boots are not run"
endif

# K168 (k168-4): two more of the PC's tests on AArch64, each script
# unchanged and booted through tools/on-aarch64.sh. Not in test64 until
# each passes (docs/tier1-tests.md).
# aarch64-schedbench-test: schedbench64-test's benchmark on 1, 2 and 4
# CPUs of the virt machine, schedbench built with AArch64's libc (as
# aarch64-wakeparts-test builds it). Emulated (TCG), so its numbers are
# only that they were measured; the checks on them are the PC's.
SCHEDBENCH_A64_LOG = $(BUILD_DIR)/aarch64/schedbench.log
aarch64-schedbench-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(SCHEDBENCH_C) -o $(C_A64_BIN)/schedbench.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/schedbench.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/schedbench
	@TFSTOOL=$(TFSTOOL_RS) TAAJ_ACCEL=tcg sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-schedbench schedbench-test.sh $(KERNEL_A64_IMAGE) $(SCHEDBENCH_A64_LOG).disk $(SCHEDBENCH_A64_LOG) $(C_A64_BIN)/schedbench
	@echo "aarch64-schedbench-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy or clang not found: the AArch64 boots are not run"
endif

# aarch64-sdhci-test: sdhci64-test's SD card and eMMC on the virt
# machine's PCIe (QEMU's sdhci-pci, as the script gives it). The script
# sets no DISK, so the virt machine has no virtio disk and the card is
# the system's disk; the test disk holds AArch64's programs.
SDHCI_A64_LOG = $(BUILD_DIR)/aarch64/sdhci.log
aarch64-sdhci-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(SDHCI_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),$(TEST_DISK_BLOCKS))
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-sdhci sdhci-test.sh $(KERNEL_A64_IMAGE) $(SDHCI_A64_LOG).disk $(SDHCI_A64_LOG)
	@echo "aarch64-sdhci-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# K168 (k168-5): more of the PC's tests on AArch64, each script
# unchanged and booted through tools/on-aarch64.sh (aarch64-smp-test,
# which has no script, as smp64-test is written). Not in test64 until
# each passes (docs/tier1-tests.md).
# aarch64-crypt-root-test: crypt-root64-test's encrypted system disk.
# Its next~~: steps are serial-type.py's since swapd-keep-1; its
# variables are by it, as aarch64-crypt-restart-test's.
CRYPT_ROOT_A64_LOG = $(BUILD_DIR)/aarch64/crypt-root.log
aarch64-crypt-root-test: export TFSTOOL_USER = ann
aarch64-crypt-root-test: export TFSTOOL_PASSWORD_FILE = $(CRYPT_ROOT_A64_LOG).pw
aarch64-crypt-root-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@printf 'sesame-ann-7\n' > $(CRYPT_ROOT_A64_LOG).pw
	$(call make-test-disk-from,$(CRYPT_ROOT_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),,,--encrypt=users)
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-crypt-root crypt-root-test.sh $(KERNEL_A64_IMAGE) $(CRYPT_ROOT_A64_LOG).disk $(CRYPT_ROOT_A64_LOG)
	@rm -f $(CRYPT_ROOT_A64_LOG).pw
	@echo "aarch64-crypt-root-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# aarch64-discard-test: discard64-test's three disks - virtio-blk-pci,
# NVMe and AHCI, as the script gives them - on the virt machine's PCIe;
# the system's disk on virtio-mmio.
DISCARD_A64_LOG = $(BUILD_DIR)/aarch64/discard.log
aarch64-discard-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(DISCARD_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-discard discard-test.sh $(KERNEL_A64_IMAGE) $(DISCARD_A64_LOG).disk $(DISCARD_A64_LOG)
	@echo "aarch64-discard-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# aarch64-kill-test: kill64-test's six machines - each disk driver
# (virtio-mmio, AHCI, NVMe, a USB stick on xHCI: the last three on
# PCIe) and the network card's (virtio-net-pci) killed mid-I/O.
KILL_A64_LOG = $(BUILD_DIR)/aarch64/kill.log
aarch64-kill-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(KILL_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	$(call make-test-disk-from,$(KILL_A64_LOG).net.disk,$(A64_USER_BIN),$(C_A64_BIN),$(HTTP_DISK_BLOCKS))
	$(call make-http-disk,$(KILL_A64_LOG).net.disk)
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-kill kill-test.sh $(KERNEL_A64_IMAGE) $(KILL_A64_LOG).disk $(KILL_A64_LOG) \
	    $(KILL_A64_LOG).net.disk $(KILL_A64_LOG).net.disk.big
	@echo "aarch64-kill-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# debugwait-test.sh on AArch64 (K262, small-kernel-1; see debugwait64-test).
.PHONY: aarch64-debugwait-test
DEBUGWAIT_A64_LOG = $(BUILD_DIR)/aarch64/debugwait.log
aarch64-debugwait-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(DEBUGWAIT_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-debugwait debugwait-test.sh $(KERNEL_A64_IMAGE) $(DEBUGWAIT_A64_LOG).disk $(DEBUGWAIT_A64_LOG)
	@echo "aarch64-debugwait-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# aarch64-usbaudio-test: usbaudio64-test's USB speaker (QEMU's
# usb-audio on xHCI, on the virt machine's PCIe), its sound written to
# a WAV file and measured.
USBAUDIO_A64_LOG = $(BUILD_DIR)/aarch64/usbaudio.log
aarch64-usbaudio-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(USBAUDIO_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-usbaudio usbaudio-test.sh $(KERNEL_A64_IMAGE) $(USBAUDIO_A64_LOG).disk $(USBAUDIO_A64_LOG)
	@echo "aarch64-usbaudio-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# aarch64-inithang-test: inithang64-test's hung init, on one CPU. The
# script asks for a q35, which aarch64-as-qemu-boot.sh takes for the
# virt machine (k168-5).
INITHANG_A64_LOG = $(BUILD_DIR)/aarch64/inithang.log
aarch64-inithang-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(INITHANG_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-inithang init-hang-test.sh $(KERNEL_A64_IMAGE) $(INITHANG_A64_LOG).disk $(INITHANG_A64_LOG)
	@echo "aarch64-inithang-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

# aarch64-smp-test: smp64-test's 20, 2 and 1 CPUs, checked by the same
# check-boot.sh (ARCH=aarch64). On a GICv3 virt machine: GICv2 takes 8
# CPUs at most, and the GIC is not what the test is about (aarch64-its-
# test boots GICv3). 90 s of silence rather than 40: twenty emulated
# CPUs (TCG). No disk, as on the PC; the boot is watched until init has
# started the shell, which check-boot.sh looks for.
SMP_A64_LOG = $(BUILD_DIR)/aarch64/smp
aarch64-smp-test: kernel-aarch64
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@for cpus in 20 2 1; do \
	    echo "Booting the AArch64 kernel with $$cpus CPU(s) on a GICv3 machine (serial log: $(SMP_A64_LOG)-$$cpus.log)..."; \
	    MACHINE=,gic-version=3 SLOTS=$$cpus UNTIL='\[init\] started:.* shell serial' QEMU_ARGS="-smp $$cpus" \
	        $(KERNEL64_DIR)/scripts/aarch64-boot.sh $(KERNEL_A64_IMAGE) $(SMP_A64_LOG)-$$cpus.log 90 \
	        || { echo "FAIL: with $$cpus CPU(s): the boot did not finish (log: $(SMP_A64_LOG)-$$cpus.log)"; exit 1; }; \
	    ARCH=aarch64 SMP=$$cpus $(KERNEL64_DIR)/scripts/check-boot.sh $(SMP_A64_LOG)-$$cpus.log > $(SMP_A64_LOG)-$$cpus.out \
	        || { tail -5 $(SMP_A64_LOG)-$$cpus.out; echo "FAIL: with $$cpus CPU(s) (all of it in $(SMP_A64_LOG)-$$cpus.out)"; exit 1; }; \
	done
	@! grep -q "left asleep" $(SMP_A64_LOG)-20.log \
	    || { echo "FAIL: 20 CPUs: the kernel left some asleep (it uses up to 256 since K74)"; exit 1; }
	@echo "aarch64-smp-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

LONGNAMES_A64_LOG = $(BUILD_DIR)/aarch64/longnames.log
aarch64-longnames-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(LIBC_DIR)/programs/clong.c -o $(C_A64_BIN)/clong.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/clong.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/clong
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-longnames longnames-test.sh $(KERNEL_A64_IMAGE) $(LONGNAMES_A64_LOG).disk $(LONGNAMES_A64_LOG) $(A64_USER_BIN) $(C_A64_BIN)/clong
	@echo "aarch64-longnames-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy or clang not found: the AArch64 boots are not run"
endif

# fstools and trimdisk give QEMU their own disk on virtio-blk-pci (and
# trimdisk's second boot NVMe): on the virt machine's PCIe.
FSTOOLS_A64_LOG = $(BUILD_DIR)/aarch64/fstools.log
aarch64-fstools-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(FSTOOLS_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@clang $(TAAJ_A64_CFLAGS) -c $(LIBC_DIR)/programs/cquota.c -o $(C_A64_BIN)/cquota.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/cquota.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/cquota
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-fstools fstools-test.sh $(KERNEL_A64_IMAGE) $(FSTOOLS_A64_LOG).disk $(FSTOOLS_A64_LOG) $(C_A64_BIN)/cquota
	@echo "aarch64-fstools-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy or clang not found: the AArch64 boots are not run"
endif

TRIMDISK_A64_LOG = $(BUILD_DIR)/aarch64/trimdisk.log
aarch64-trimdisk-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64),yes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) sh tools/on-aarch64.sh $(KERNEL64_DIR)/scripts $(BUILD_DIR)/aarch64/shim-trimdisk trimdisk-test.sh $(KERNEL_A64_IMAGE) $(TRIMDISK_A64_LOG).disk $(TRIMDISK_A64_LOG) $(A64_USER_BIN)
	@echo "aarch64-trimdisk-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 boots are not run"
endif

aarch64-pages-test: kernel-aarch64 user-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@clang $(TAAJ_A64_CFLAGS) -c $(PAGES_C) -o $(C_A64_BIN)/pages.o && ld.lld $(TAAJ_A64_LDFLAGS) $(C_A64_BIN)/pages.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/pages
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/pages-test.sh aarch64 $(KERNEL_A64_IMAGE) $(PAGES_A64_LOG).disk $(PAGES_A64_LOG) $(C_A64_BIN)/pages
	@echo "aarch64-pages-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 pages boot is not run"
endif

# NASM on TheTaaJ (J23): it assembles the BIOS loader's own sources
# there, with its Makefiles' command lines, and each file it writes -
# stage1.bin and its listing, mbr.bin, diskboot.bin, stage2.o,
# longmode.o, mbr.bin taken apart by ndisasm - is the host's NASM's,
# byte for byte (kernel64/scripts/nasm-test.sh).
NASM64_LOG    = $(BUILD_DIR)/nasm64.log
NASM_A64_LOG  = $(BUILD_DIR)/aarch64/nasm.log
nasm64-test: iso64 nasm64 nasm-host tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/nasm-test.sh x86_64 $(ISO64_IMG) $(NASM64_LOG).disk $(NASM64_LOG) $(NASM_X86_DIR) $(NASM_HOST_DIR) $(BOOTLOADER_DIR)
	@echo "nasm64-test passed"
else
	@echo "FAIL: nasm needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-nasm-test: kernel-aarch64 nasm-aarch64 nasm-host tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/nasm-test.sh aarch64 $(KERNEL_A64_IMAGE) $(NASM_A64_LOG).disk $(NASM_A64_LOG) $(NASM_A64_DIR) $(NASM_HOST_DIR) $(BOOTLOADER_DIR)
	@echo "aarch64-nasm-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 nasm boot is not run"
endif

aarch64-tcc-test: kernel-aarch64 user-aarch64 tcc-aarch64 zlib-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) EDIT=$(A64_USER_BIN)/edit LIBZ_A=$(C_A64_BIN)/libz.a $(KERNEL64_DIR)/scripts/tcc-test.sh aarch64 $(KERNEL_A64_IMAGE) $(TCC_A64_LOG).disk $(TCC_A64_LOG) $(TCC_A64_DIR) $(C_A64_BIN)/libc.a
	@echo "aarch64-tcc-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 tcc boot is not run"
endif

# lldb64-test's on AArch64: debugserver there, lldb here (lldb-1). After
# HAVE_A64, which the ifeq reads as the Makefile is read.
LLDB_A64_LOG = $(BUILD_DIR)/aarch64/lldb.log
ifneq ($(HAVE_LLDB),yes)
aarch64-lldb-test:
	@echo "aarch64-lldb-test skipped: no lldb (sudo apt install lldb, or LLDB=PATH)"
else
aarch64-lldb-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(LLDB_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN))
	@clang $(TAAJ_A64_CFLAGS) -O0 -g -c $(DEBUGEE_C) -o $(C_A64_BIN)/debugee.o
	@ld.lld $(filter-out -s,$(TAAJ_A64_LDFLAGS)) $(C_A64_BIN)/debugee.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/debugee
	@$(call put-program,$(LLDB_A64_LOG).disk,debugee,$(C_A64_BIN)/debugee)
	$(call sign-disk-for,$(LLDB_A64_LOG).disk,debugee=$(C_A64_BIN)/debugee)
	@$(KERNEL64_DIR)/scripts/lldb-test.sh aarch64 $(KERNEL_A64_IMAGE) $(LLDB_A64_LOG).disk $(LLDB_A64_LOG) $(C_A64_BIN)/debugee
	@echo "aarch64-lldb-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 lldb boot is not run"
endif
endif

# LLDB on TheTaaJ itself, on AArch64 (K262 step 2, k262-2): as
# lldb64-native-test, with lldb-aarch64's lldb - and debugloop broken
# into there too (k262-3), and k262-4's source lines, expressions and
# signal frames.
LLDB_A64_NATIVE_LOG = $(BUILD_DIR)/aarch64/lldb-native.log
aarch64-lldb-native-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs lldb-aarch64
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(LLDB_A64_NATIVE_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),65536)
	@clang $(TAAJ_A64_CFLAGS) -O0 -g -c $(DEBUGEE_C) -o $(C_A64_BIN)/debugee.o
	@ld.lld $(filter-out -s,$(TAAJ_A64_LDFLAGS)) $(C_A64_BIN)/debugee.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/debugee
	@clang $(TAAJ_A64_CFLAGS) -O0 -g -c $(DEBUGLOOP_C) -o $(C_A64_BIN)/debugloop.o
	@ld.lld $(filter-out -s,$(TAAJ_A64_LDFLAGS)) $(C_A64_BIN)/debugloop.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/debugloop
	@clang $(TAAJ_A64_CFLAGS) -O0 -g -c $(DEBUGSIGNAL_C) -o $(C_A64_BIN)/debugsignal.o
	@ld.lld $(filter-out -s,$(TAAJ_A64_LDFLAGS)) $(C_A64_BIN)/debugsignal.o $(C_A64_BIN)/libc.a -o $(C_A64_BIN)/debugsignal
	@$(call put-program,$(LLDB_A64_NATIVE_LOG).disk,debugee,$(C_A64_BIN)/debugee)
	@$(call put-program,$(LLDB_A64_NATIVE_LOG).disk,debugloop,$(C_A64_BIN)/debugloop)
	@$(call put-program,$(LLDB_A64_NATIVE_LOG).disk,debugsignal,$(C_A64_BIN)/debugsignal)
	@$(call put-program,$(LLDB_A64_NATIVE_LOG).disk,lldb,$(LLVM_A64_DIR)/bin/lldb)
	$(call sign-disk-for,$(LLDB_A64_NATIVE_LOG).disk,debugee=$(C_A64_BIN)/debugee debugloop=$(C_A64_BIN)/debugloop debugsignal=$(C_A64_BIN)/debugsignal lldb=$(LLVM_A64_DIR)/bin/lldb)
	@TFSTOOL=$(TFSTOOL_RS) tools/lldb-native-test.sh aarch64 $(KERNEL_A64_IMAGE) $(LLDB_A64_NATIVE_LOG).disk $(LLDB_A64_NATIVE_LOG) $(C_A64_BIN)/debugee
	@echo "aarch64-lldb-native-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 native lldb boot is not run"
endif

# C++ (journal entry 072): LLVM's runtimes - libunwind, libc++abi and
# libc++, in ports/llvm - cross-compiled for each CPU into one libc++.a
# by tools/build-cxx.sh, which says what is in it and what is left out;
# and the C++ programs in libc/programs, each one .cpp file, linked with
# libc++.a and libc.a by user/cxx.ld (user.ld, keeping the tables a
# throw needs to unwind the stack). libc++.a is rebuilt only when
# something it is made of changes: it takes a few minutes.
#
# To build one of your own: make cxx64 CXX_PROGRAMS=name (with
# libc/programs/name.cpp); it is then build/cxx/x86_64/bin/name.
CXX_X86_DIR   = $(BUILD_DIR)/cxx/x86_64
CXX_A64_DIR   = $(BUILD_DIR)/cxx/aarch64
CXX_PROGRAMS  = cxxhello cxxlib cxxfs
# Built and tested, not put on the run disk (k216-shared-7): cxxnew, a
# program's own operator new, which must reach libc++.so's code too.
CXX_TEST_PROGRAMS = cxxnew
CXX64_LOG     = $(BUILD_DIR)/cxx64.log
CXX_A64_LOG   = $(BUILD_DIR)/aarch64/cxx.log
CXX_SOURCES  := $(shell find ports/llvm/libcxx ports/llvm/libcxxabi ports/llvm/libunwind $(LIBC_DIR)/include -type f 2>/dev/null) \
                ports/llvm/taaj/__config_site tools/build-cxx.sh
# Not freestanding, as the C programs are: C++'s library is the hosted
# one. __TAAJ__ says which system it is for (libc++'s locale choice, its
# clock), as tcc on TheTaaJ says it of itself. thread_local is ELF
# thread-local storage, as in C (entry 104; -femulated-tls before).
TAAJ_CXX_BASE     = --target=x86_64-unknown-none-elf -std=c++20 -O2 -fno-stack-protector -fno-pic -mno-red-zone \
                    -nostdlibinc -D__TAAJ__ -ffunction-sections -fdata-sections
TAAJ_A64_CXX_BASE = --target=aarch64-unknown-none-elf -std=c++20 -O2 -fno-stack-protector -fno-pic \
                    -nostdlibinc -D__TAAJ__ -ffunction-sections -fdata-sections
# C++'s headers first: libc++'s <stdlib.h> wraps the C library's. A C++
# program gets the stack protector and probes (K26); libc++ and the LLVM
# port, built with the base alone, do not yet.
TAAJ_CXXFLAGS     = $(TAAJ_CXX_BASE) $(TAAJ_STACK_FLAGS) -Wall -Wextra -Werror -nostdinc++ -isystem $(CXX_X86_DIR)/include/c++/v1 \
                    -isystem $(CXX_X86_DIR)/include -isystem $(LIBC_DIR)/include
TAAJ_A64_CXXFLAGS = $(TAAJ_A64_CXX_BASE) $(TAAJ_STACK_FLAGS) -Wall -Wextra -Werror -nostdinc++ -isystem $(CXX_A64_DIR)/include/c++/v1 \
                    -isystem $(CXX_A64_DIR)/include -isystem $(LIBC_DIR)/include
TAAJ_CXX_LDFLAGS     = -static -nostdlib --gc-sections -s --eh-frame-hdr -T user/cxx.ld
TAAJ_A64_CXX_LDFLAGS = $(TAAJ_CXX_LDFLAGS) -z max-page-size=4096 $(TAAJ_A64_SEGMENTS)

# After the host's LLVM (only after: host-llvm builds it once, and a
# newer one does not make libc++ again), which compiles it. Without
# this, a fresh checkout's make -j4 rustc64 started libc++ beside the
# host's LLVM, before it was there (rustc-aarch64-1).
$(CXX_X86_DIR)/libc++.a: $(CXX_SOURCES) | host-llvm
	$(need-host-llvm)
	@LLVM_AR=$(LLVM_AR) tools/build-cxx.sh x86_64 $(CXX_X86_DIR) "$(TAAJ_CXX_BASE)"

$(CXX_A64_DIR)/libc++.a: $(CXX_SOURCES) | host-llvm
	$(need-host-llvm)
	@LLVM_AR=$(LLVM_AR) tools/build-cxx.sh aarch64 $(CXX_A64_DIR) "$(TAAJ_A64_CXX_BASE)"

# host-llvm: cxx64's own programs are compiled with LLVM 23's clang too,
# and its make of libc++.a runs only once host-llvm is done.
cxx64: libc64 host-llvm
ifeq ($(HAVE_CC),yes)
	@$(MAKE) --no-print-directory $(CXX_X86_DIR)/libc++.a
	@mkdir -p $(CXX_X86_DIR)/bin
	@for program in $(CXX_PROGRAMS) $(CXX_TEST_PROGRAMS); do \
	    echo "  CXX     $$program.cpp"; \
	    clang $(TAAJ_CXXFLAGS) -c $(LIBC_DIR)/programs/$$program.cpp -o $(CXX_X86_DIR)/bin/$$program.o || exit 1; \
	    ld.lld $(TAAJ_CXX_LDFLAGS) $(CXX_X86_DIR)/bin/$$program.o $(CXX_X86_DIR)/libc++.a $(LIBC_A) \
	        -o $(CXX_X86_DIR)/bin/$$program || exit 1; \
	done
else
	@echo "Clang or lld not found: no C++ (sudo apt install clang lld)"
endif

cxx-aarch64: cprogs-aarch64 host-llvm
ifeq ($(HAVE_CC),yes)
	@$(MAKE) --no-print-directory $(CXX_A64_DIR)/libc++.a
	@mkdir -p $(CXX_A64_DIR)/bin
	@for program in $(CXX_PROGRAMS) $(CXX_TEST_PROGRAMS); do \
	    echo "  CXX     $$program.cpp (AArch64)"; \
	    clang $(TAAJ_A64_CXXFLAGS) -c $(LIBC_DIR)/programs/$$program.cpp -o $(CXX_A64_DIR)/bin/$$program.o || exit 1; \
	    ld.lld $(TAAJ_A64_CXX_LDFLAGS) $(CXX_A64_DIR)/bin/$$program.o $(CXX_A64_DIR)/libc++.a $(C_A64_BIN)/libc.a \
	        -o $(CXX_A64_DIR)/bin/$$program || exit 1; \
	done
else
	@echo "Clang or lld not found: no C++ for AArch64 (sudo apt install clang lld)"
endif

# C++ as shared libraries (K216 step 7, k216-shared-7): libunwind.so
# and libc++.so (libc++abi in it), the same sources as libc++.a built a
# second time position-independent by tools/build-cxx.sh (its "shared"
# mode says how), against libc.so - and the C++ programs linked with
# them, in CXX_DIR/dynamic: compiled -fPIE -fno-plt, linked -pie -z now
# with libc_nonshared.a, as a C program linked with libc.so is
# (build-libc-so.sh). No linker script: lld's own layout of a dynamic
# program keeps .eh_frame, .eh_frame_hdr (PT_GNU_EH_FRAME) and
# .dynamic, which libunwind (through dl_iterate_phdr) and imaged read;
# user.ld throws the first away and cxx.ld has no .dynamic. imaged
# links them ahead of time with /system/lib's libraries (the libc,
# libunwind and libc++ packages, below), and every start keeps its own
# random addresses.
CXX_SHARED_PROGRAMS = $(CXX_PROGRAMS) $(CXX_TEST_PROGRAMS)
# cxx-shared ARCH CXX_DIR C_DIR BASE CXXFLAGS LDFLAGS: the libraries, then
# the programs (each again only when its source, or a library it is
# linked with, is newer than it).
define cxx-shared
	@[ -f $(2)/shared/libc++.so ] && [ -z "$$(find $(CXX_SOURCES) $(3)/libc.so -newer $(2)/shared/libc++.so -print -quit)" ] \
	    || LLVM_AR=$(LLVM_AR) LLVM_NM=$(LLVM_NM) tools/build-cxx.sh $(1) $(2) "$(4)" shared $(3)
	@mkdir -p $(2)/dynamic
	@for program in $(CXX_SHARED_PROGRAMS); do \
	    [ -f $(2)/dynamic/$$program ] && [ -z "$$(find $(LIBC_DIR)/programs/$$program.cpp $(2)/shared/libc++.so $(3)/libc.so -newer $(2)/dynamic/$$program -print -quit)" ] && continue; \
	    echo "  CXX     $$program.cpp (linked with libc++.so, $(1))"; \
	    clang $(patsubst -fno-pic,-fPIE -fno-plt,$(5)) -c $(LIBC_DIR)/programs/$$program.cpp -o $(2)/dynamic/$$program.o || exit 1; \
	    ld.lld -pie -z now -nostdlib --gc-sections -s --eh-frame-hdr $(6) $(2)/dynamic/$$program.o $(3)/libc_nonshared.a \
	        $(2)/shared/libc++.so $(2)/shared/libunwind.so $(3)/libc.so -o $(2)/dynamic/$$program || exit 1; \
	done
endef
.PHONY: cxx-shared64 cxx-shared-aarch64
cxx-shared64: cxx64 libc-shared64
ifeq ($(HAVE_CC),yes)
	$(call cxx-shared,x86_64,$(CXX_X86_DIR),$(C_BIN),$(TAAJ_CXX_BASE),$(TAAJ_CXXFLAGS),)
endif
cxx-shared-aarch64: cxx-aarch64 libc-shared-aarch64
ifeq ($(HAVE_CC),yes)
	$(call cxx-shared,aarch64,$(CXX_A64_DIR),$(C_A64_BIN),$(TAAJ_A64_CXX_BASE),$(TAAJ_A64_CXXFLAGS),-z max-page-size=65536)
endif

# Their packages (k216-shared-7), as the base libc package (shlib-12):
# signed by the build's key, each owning its library at /system/lib,
# where imaged finds a program's DT_NEEDED by name and nowhere else.
#   libunwind  lib/libunwind.so, needs libc: the one unwinder, for C++
#              and for Rust's std (libstd-*.so needs it too)
#   libc++     lib/libc++.so, needs libc and libunwind
# On the run disk with libc's (RUN_LIBC_PACKAGE); on cxx-test's disk.
LIBUNWIND_PKG_X86 = $(CXX_X86_DIR)/libunwind-$(PACKAGE_VERSION).pkg
LIBUNWIND_PKG_A64 = $(CXX_A64_DIR)/libunwind-$(PACKAGE_VERSION).pkg
LIBCXX_PKG_X86    = $(CXX_X86_DIR)/libc++-$(PACKAGE_VERSION).pkg
LIBCXX_PKG_A64    = $(CXX_A64_DIR)/libc++-$(PACKAGE_VERSION).pkg
# cxx-packages DIR: both packages from DIR/shared.
define cxx-packages
	@[ -f $(1)/shared/libunwind.so ] && [ -f $(1)/shared/libc++.so ] || { echo "FAIL: no libc++.so build in $(1) (make cxx-shared64 or cxx-shared-aarch64)" >&2; exit 1; }
	@$(PKGTOOL) pack $(1)/libunwind-$(PACKAGE_VERSION).pkg --key $(SIGNING_KEY).seed --name libunwind --version $(PACKAGE_VERSION) \
	    --summary "the unwinder of C++ exceptions and Rust panics, shared: libunwind.so" --needs libc --dir lib \
	    --file lib/libunwind.so=$(1)/shared/libunwind.so > /dev/null
	@$(PKGTOOL) pack $(1)/libc++-$(PACKAGE_VERSION).pkg --key $(SIGNING_KEY).seed --name libc++ --version $(PACKAGE_VERSION) \
	    --summary "the C++ standard library and its runtime, shared: libc++.so" --needs libc --needs libunwind --dir lib \
	    --file lib/libc++.so=$(1)/shared/libc++.so > /dev/null
endef
.PHONY: cxx-package64 cxx-package-aarch64
cxx-package64: cxx-shared64 libc-package64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call cxx-packages,$(CXX_X86_DIR))
endif
cxx-package-aarch64: cxx-shared-aarch64 libc-package-aarch64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	$(call cxx-packages,$(CXX_A64_DIR))
endif

# The C++ programs on TheTaaJ: cxxlib's checks of the language's runtime
# and the library, an exception nobody catches, cxxhello.
# And the same programs linked with libc++.so (k216-shared-7): DYN_DIR
# and the three packages, sh and top for the script's dynamic part.
cxx64-test: iso64 user64 cprogs64 cxx64 cxx-package64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) DYN_DIR=$(CXX_X86_DIR)/dynamic SH=$(C_BIN)/sh TOP=$(USER_BIN)/top \
	    LIBC_PKG=$(CURDIR)/$(LIBC_PKG_X86) UNWIND_PKG=$(CURDIR)/$(LIBUNWIND_PKG_X86) CXX_PKG=$(CURDIR)/$(LIBCXX_PKG_X86) BUILD_PUB=$(CURDIR)/$(SIGNING_KEY).pub \
	    $(KERNEL64_DIR)/scripts/cxx-test.sh x86_64 $(ISO64_IMG) $(CXX64_LOG).disk $(CXX64_LOG) $(CXX_X86_DIR)/bin
	@echo "cxx64-test passed"
else
	@echo "FAIL: C++ needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-cxx-test: kernel-aarch64 user-aarch64 cprogs-aarch64 cxx-aarch64 cxx-package-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) PKGTOOL=$(CURDIR)/$(PKGTOOL) DYN_DIR=$(CXX_A64_DIR)/dynamic SH=$(C_A64_BIN)/sh TOP=$(A64_USER_BIN)/top \
	    LIBC_PKG=$(CURDIR)/$(LIBC_PKG_A64) UNWIND_PKG=$(CURDIR)/$(LIBUNWIND_PKG_A64) CXX_PKG=$(CURDIR)/$(LIBCXX_PKG_A64) BUILD_PUB=$(CURDIR)/$(SIGNING_KEY).pub \
	    $(KERNEL64_DIR)/scripts/cxx-test.sh aarch64 $(KERNEL_A64_IMAGE) $(CXX_A64_LOG).disk $(CXX_A64_LOG) $(CXX_A64_DIR)/bin
	@echo "aarch64-cxx-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 C++ boot is not run"
endif

# LLVM (journal entry 073): LLVM itself, in ports/llvm/llvm, cross-
# compiled for TheTaaJ by tools/build-llvm.py, which does what LLVM's
# CMake build would for this configuration: the configured headers
# (values in ports/llvm/taaj/llvm-config.txt), TableGen with the host's
# llvm-tblgen and clang-tblgen of the same release (tools/build-host-
# llvm.sh), the libraries and the tools. Only
# what changed is built again; the first build compiles some 230 files.
#
# C++17, LLVM's own standard; without exceptions or RTTI, as LLVM is
# built everywhere; and -w, since the warnings are upstream's to mind.
LLVM_X86_DIR  = $(BUILD_DIR)/llvm/x86_64
LLVM_A64_DIR  = $(BUILD_DIR)/llvm/aarch64
# lld is ld.lld and, since selfbuild-3, lld-link (lld's COFF linker: the
# same program under that name), for the UEFI loaders built on TheTaaJ.
LLVM_TOOLS    = llvm-tblgen llvm-mc llvm-ar llvm-objcopy llvm-nm llc clang lld
CLANG_TBLGEN  = $(HOST_LLVM)/bin/clang-tblgen
# override: the night runner (tools/night-test.py) and the old way of
# building, `make LLVM_TBLGEN=...` from LLVM 18's env.sh, name LLVM 18's
# on the command line - for LLVM 23's .td files, and as the host tools
# whose output TheTaaJ's must match, it must be 23's.
override LLVM_TBLGEN := $(HOST_LLVM)/bin/llvm-tblgen
LLVM64_LOG    = $(BUILD_DIR)/llvm64.log
LLVM_A64_LOG  = $(BUILD_DIR)/aarch64/llvm.log
TAAJ_LLVM_CXXFLAGS     = $(TAAJ_CXX_BASE) -std=c++17 -fno-rtti -fno-exceptions -w -nostdinc++ \
                         -isystem $(CXX_X86_DIR)/include/c++/v1 -isystem $(CXX_X86_DIR)/include -isystem $(LIBC_DIR)/include
TAAJ_A64_LLVM_CXXFLAGS = $(TAAJ_A64_CXX_BASE) -std=c++17 -fno-rtti -fno-exceptions -w -nostdinc++ \
                         -isystem $(CXX_A64_DIR)/include/c++/v1 -isystem $(CXX_A64_DIR)/include -isystem $(LIBC_DIR)/include
TAAJ_LLVM_CFLAGS       = --target=x86_64-unknown-none-elf -std=c11 -O2 -fno-stack-protector -fno-pic -mno-red-zone \
                         -nostdlibinc -isystem $(LIBC_DIR)/include -w
TAAJ_A64_LLVM_CFLAGS   = --target=aarch64-unknown-none-elf -std=c11 -O2 -fno-stack-protector -fno-pic \
                         -nostdlibinc -isystem $(LIBC_DIR)/include -w

# The host's LLVM, if it is not built yet (an hour or two, once).
# host-llvm-all (K166): the build with every Tier 1-3 target, beside the
# one in use (host-tools/llvm-23.1.5-all; 22 minutes and 490 MB on
# TheJat-WSL, the build directory deleted after) - built, not switched to.
host-llvm:
	@HOST_LLVM_NAME=$(HOST_LLVM_NAME) sh tools/build-host-llvm.sh
host-llvm-all:
	@HOST_LLVM_NAME=llvm-$(HOST_LLVM_VERSION)-all sh tools/build-host-llvm.sh

# glslang 16.7.0's glslangValidator for the host (k230-llvmpipe-1),
# pinned by its source's SHA-256: Mesa's Vulkan build compiles its own
# shaders with it (lavapipe). A minute or two, once.
.PHONY: host-glslang
host-glslang:
	@sh tools/build-host-glslang.sh

llvm64: cxx64 host-llvm
ifeq ($(HAVE_CC),yes)
	@LLVM_TBLGEN=$(LLVM_TBLGEN) CLANG_TBLGEN=$(abspath $(CLANG_TBLGEN)) LLVM_AR=$(LLVM_AR) LLVM_TARGETS="$(LLVM_PORT_TARGETS)" \
	    TAAJ_LLVM_LINK="ld.lld $(TAAJ_CXX_LDFLAGS) {objects} $(CXX_X86_DIR)/libc++.a $(LIBC_A) -o {output}" \
	    python3 tools/build-llvm.py x86_64 $(LLVM_X86_DIR) "$(TAAJ_LLVM_CXXFLAGS)" "$(TAAJ_LLVM_CFLAGS)" $(LLVM_TOOLS)
else
	@echo "Clang or lld not found: no LLVM (sudo apt install clang lld)"
endif

llvm-aarch64: cxx-aarch64 host-llvm
ifeq ($(HAVE_CC),yes)
	@LLVM_TBLGEN=$(LLVM_TBLGEN) CLANG_TBLGEN=$(abspath $(CLANG_TBLGEN)) LLVM_AR=$(LLVM_AR) LLVM_TARGETS="$(LLVM_PORT_TARGETS)" \
	    TAAJ_LLVM_LINK="ld.lld $(TAAJ_A64_CXX_LDFLAGS) {objects} $(CXX_A64_DIR)/libc++.a $(C_A64_BIN)/libc.a -o {output}" \
	    python3 tools/build-llvm.py aarch64 $(LLVM_A64_DIR) "$(TAAJ_A64_LLVM_CXXFLAGS)" "$(TAAJ_A64_LLVM_CFLAGS)" $(LLVM_TOOLS)
else
	@echo "Clang or lld not found: no LLVM for AArch64 (sudo apt install clang lld)"
endif

# LLDB on TheTaaJ (K262, journal NNN-k262-2): the lldb program, built by
# tools/build-llvm.py beside clang - in llvm64's tree and with its tools
# named too, since LLDB is made of Clang's libraries and an object built
# with another include path would be built again. Not in llvm64 itself:
# some 800 more files, which clang's users need not wait for. Its
# TableGen jobs need the host's lldb-tblgen (tools/build-host-lldb-
# tblgen.sh: a minute or two, once). Kind to the machine:
#   CARGO_BUILD_JOBS=2 nice -n 19 make lldb64 LLVM_JOBS=2
LLDB_TBLGEN   = $(HOST_LLVM)/bin/lldb-tblgen
host-lldb-tblgen: host-llvm
	@sh tools/build-host-lldb-tblgen.sh

lldb64: llvm64 host-lldb-tblgen
ifeq ($(HAVE_CC),yes)
	@LLVM_TBLGEN=$(LLVM_TBLGEN) CLANG_TBLGEN=$(abspath $(CLANG_TBLGEN)) LLDB_TBLGEN=$(abspath $(LLDB_TBLGEN)) \
	    LLVM_AR=$(LLVM_AR) TAAJ_LLVM_LINK="ld.lld $(TAAJ_CXX_LDFLAGS) {objects} $(CXX_X86_DIR)/libc++.a $(LIBC_A) -o {output}" \
	    python3 tools/build-llvm.py x86_64 $(LLVM_X86_DIR) "$(TAAJ_LLVM_CXXFLAGS)" "$(TAAJ_LLVM_CFLAGS)" $(LLVM_TOOLS) lldb
else
	@echo "Clang or lld not found: no LLDB (sudo apt install clang lld)"
endif

lldb-aarch64: llvm-aarch64 host-lldb-tblgen
ifeq ($(HAVE_CC),yes)
	@LLVM_TBLGEN=$(LLVM_TBLGEN) CLANG_TBLGEN=$(abspath $(CLANG_TBLGEN)) LLDB_TBLGEN=$(abspath $(LLDB_TBLGEN)) \
	    LLVM_AR=$(LLVM_AR) TAAJ_LLVM_LINK="ld.lld $(TAAJ_A64_CXX_LDFLAGS) {objects} $(CXX_A64_DIR)/libc++.a $(C_A64_BIN)/libc.a -o {output}" \
	    python3 tools/build-llvm.py aarch64 $(LLVM_A64_DIR) "$(TAAJ_A64_LLVM_CXXFLAGS)" "$(TAAJ_A64_LLVM_CFLAGS)" $(LLVM_TOOLS) lldb
else
	@echo "Clang or lld not found: no LLDB for AArch64 (sudo apt install clang lld)"
endif

# LLVM's JIT for TheTaaJ (K230, k230-llvmpipe-1): the libraries Mesa's
# llvmpipe links - LLVM's code generator for this CPU, MCJIT and ORC
# (ExecutionEngine), the new pass manager - built by tools/build-llvm.py's
# lib: mode (archived, linked into nothing) and named for Mesa's build
# by the llvm-config tools/build-mesa.sh writes. With threads (LLVM_
# ENABLE_THREADS=1, as rustc's LLVM): llvmpipe's and lavapipe's
# compiles may run on more than one thread; and with this CPU's target
# named the native one (LLVM_NATIVE_TARGET=1: InitializeNativeTarget,
# which every JIT calls, sets up X86). So its own tree, not llvm64's:
# config.h and llvm-config.h differ, and every object with them. Code made
# at run time goes through LLVM's own SectionMemoryManager: mmap(RW),
# write, mprotect(RX) - libc passes it to the kernel's jit handle
# (jit-1) in a program whose manifest says `uses jit`. Some 1800 files,
# about half an hour at LLVM_JOBS=6.
# (LLVM_JIT_X86_DIR is set with Mesa's names, above: mesa64 needs it.)
LLVM_JIT_LIBS    = lib:MCJIT lib:OrcJIT lib:X86CodeGen lib:X86AsmParser lib:X86Disassembler lib:MCDisassembler \
                   lib:BitWriter lib:Coroutines lib:Passes lib:ipo lib:InstCombine lib:ScalarOpts lib:TransformUtils
.PHONY: llvm-jit64
llvm-jit64: cxx64 host-llvm
ifeq ($(HAVE_CC),yes)
	@LLVM_TBLGEN=$(LLVM_TBLGEN) LLVM_AR=$(LLVM_AR) LLVM_ENABLE_THREADS=1 LLVM_NATIVE_TARGET=1 \
	    python3 tools/build-llvm.py x86_64 $(LLVM_JIT_X86_DIR) "$(TAAJ_LLVM_CXXFLAGS)" "$(TAAJ_LLVM_CFLAGS)" $(LLVM_JIT_LIBS)
else
	@echo "Clang or lld not found: no LLVM JIT (sudo apt install clang lld)"
endif

# LLVM's tools - llvm-tblgen, llc, llvm-mc, clang, ld.lld - and work for
# them, on a run disk of their own, to try by hand: they take 177 MB, ten
# times the usual run disk. The disk is the usual one in every other way
# (it is made by run-disk), and big: 65536 blocks, 256 MiB (one made
# smaller, before E4, is made again: a link does not fit). Boot it with
#   make run64 RUN_DISK=build/llvm-disk.img
#   make run-aarch64 RUN_A64_DISK=build/aarch64/llvm-disk.img
# Not part of run-disk: the first LLVM build takes many minutes.
LLVM_DISK     = $(BUILD_DIR)/llvm-disk.img
# The C toolchain by name (clang-manifest-1): put-llvm.sh puts the tools
# in /bin, and they are signed into /bin/signed with the run disk's
# programs (run-disk's DISK.tosign), so `clang x.c -o x` gets
# user/manifests/clang.manifest's names - ld.lld, llvm-ar, and since
# llvm-manifests-1 llc, llvm-mc and llvm-tblgen theirs - and no `with
# files` is needed.
LLVM_SIGNED_X86 = clang=$(LLVM_X86_DIR)/bin/clang ld.lld=$(LLVM_X86_DIR)/bin/lld llvm-ar=$(LLVM_X86_DIR)/bin/llvm-ar \
                  llc=$(LLVM_X86_DIR)/bin/llc llvm-mc=$(LLVM_X86_DIR)/bin/llvm-mc llvm-tblgen=$(LLVM_X86_DIR)/bin/llvm-tblgen
LLVM_SIGNED_A64 = clang=$(LLVM_A64_DIR)/bin/clang ld.lld=$(LLVM_A64_DIR)/bin/lld llvm-ar=$(LLVM_A64_DIR)/bin/llvm-ar \
                  llc=$(LLVM_A64_DIR)/bin/llc llvm-mc=$(LLVM_A64_DIR)/bin/llvm-mc llvm-tblgen=$(LLVM_A64_DIR)/bin/llvm-tblgen
LLVM_A64_DISK = $(BUILD_DIR)/aarch64/llvm-disk.img
llvm-put: llvm64 cprogs64 zlib64
	@[ ! -f $(LLVM_DISK) ] || [ $$(stat -c %s $(LLVM_DISK)) -ge $$((65536 * 4096)) ] \
	    || { rm -f $(LLVM_DISK) && echo "$(LLVM_DISK) was smaller than the 256 MiB the tools need: making it again"; }
	@$(MAKE) --no-print-directory run-disk RUN_DISK=$(LLVM_DISK) RUN_DISK_BLOCKS=65536
	@TFSTOOL=$(TFSTOOL_RS) LLVM_TBLGEN=$(LLVM_TBLGEN) sh tools/put-llvm.sh $(LLVM_DISK) $(LLVM_X86_DIR)/bin $(C_BIN)
	$(call sign-disk-for,$(LLVM_DISK),$(LLVM_SIGNED_X86))

llvm-put-aarch64: llvm-aarch64 cprogs-aarch64 zlib-aarch64
	@[ ! -f $(LLVM_A64_DISK) ] || [ $$(stat -c %s $(LLVM_A64_DISK)) -ge $$((65536 * 4096)) ] \
	    || { rm -f $(LLVM_A64_DISK) && echo "$(LLVM_A64_DISK) was smaller than the 256 MiB the tools need: making it again"; }
	@$(MAKE) --no-print-directory run-aarch64-disk RUN_A64_DISK=$(LLVM_A64_DISK) RUN_DISK_BLOCKS=65536
	@TFSTOOL=$(TFSTOOL_RS) LLVM_TBLGEN=$(LLVM_TBLGEN) sh tools/put-llvm.sh $(LLVM_A64_DISK) $(LLVM_A64_DIR)/bin $(C_A64_BIN)
	$(call sign-disk-for,$(LLVM_A64_DISK),$(LLVM_SIGNED_A64))

# llvm-tblgen on TheTaaJ, writing what LLVM's own build writes first -
# the value types and the intrinsics - compared byte for byte with the
# host's llvm-tblgen.
llvm64-test: iso64 llvm64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) LLVM_TBLGEN=$(LLVM_TBLGEN) SIGNING=$(SIGNING_KEY) PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/llvm-test.sh x86_64 $(ISO64_IMG) $(LLVM64_LOG).disk $(LLVM64_LOG) $(LLVM_X86_DIR)/bin
	@echo "llvm64-test passed"
else
	@echo "FAIL: LLVM needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-llvm-test: kernel-aarch64 llvm-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) LLVM_TBLGEN=$(LLVM_TBLGEN) SIGNING=$(SIGNING_KEY) PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/llvm-test.sh aarch64 $(KERNEL_A64_IMAGE) $(LLVM_A64_LOG).disk $(LLVM_A64_LOG) $(LLVM_A64_DIR)/bin
	@echo "aarch64-llvm-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 LLVM boot is not run"
endif

# clang on TheTaaJ (journal entry 075): it compiles TheTaaJ's eleven C
# programs, with the options the build gives them, and writes the same
# objects, assembly and preprocessed C as the host's clang 18.1.3. And
# lld (entry 076) links them there into the very programs the build
# links here (C_BIN), one of which then runs. With the libc and
# libc-dev packages in use (shlib-12, libc-dev-1), clang links a dynamic
# program (-pie), and with no flags at all a static PIE from
# /system/include's headers and /system/lib's libc.a and user.ld.
CLANG64_LOG   = $(BUILD_DIR)/clang64.log
CLANG_A64_LOG = $(BUILD_DIR)/aarch64/clang.log
clang64-test: iso64 llvm64 cprogs64 libc-package64 libc-dev-package64 tfstool-rs
ifeq ($(HAVE_CC),yes)
	@TFSTOOL=$(TFSTOOL_RS) LLVM_TBLGEN=$(LLVM_TBLGEN) LIBC_PKG=$(LIBC_PKG_X86) LIBC_DEV_PKG=$(LIBC_DEV_PKG_X86) SIGNING=$(SIGNING_KEY) SH=$(C_BIN)/sh PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/clang-test.sh x86_64 $(ISO64_IMG) $(CLANG64_LOG).disk $(CLANG64_LOG) $(LLVM_X86_DIR)/bin $(C_BIN)
	@echo "clang64-test passed"
else
	@echo "FAIL: clang needs clang and lld on the host (sudo apt install clang lld)"; exit 1
endif

aarch64-clang-test: kernel-aarch64 llvm-aarch64 cprogs-aarch64 libc-package-aarch64 libc-dev-package-aarch64 tfstool-rs
ifeq ($(HAVE_A64)$(HAVE_CC),yesyes)
	@mkdir -p $(BUILD_DIR)/aarch64
	@TFSTOOL=$(TFSTOOL_RS) LLVM_TBLGEN=$(LLVM_TBLGEN) LIBC_PKG=$(LIBC_PKG_A64) LIBC_DEV_PKG=$(LIBC_DEV_PKG_A64) SIGNING=$(SIGNING_KEY) SH=$(C_A64_BIN)/sh PKGTOOL=$(CURDIR)/$(PKGTOOL) $(KERNEL64_DIR)/scripts/clang-test.sh aarch64 $(KERNEL_A64_IMAGE) $(CLANG_A64_LOG).disk $(CLANG_A64_LOG) $(LLVM_A64_DIR)/bin $(C_A64_BIN)
	@echo "aarch64-clang-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 clang boot is not run"
endif

# rustc on TheTaaJ (J21): Rust's compiler, 1.100.0, built for x86_64
# TheTaaJ by tools/build-rustc.sh - the release's source, downloaded once
# into host-tools/, with ports/rustc's changes; its first build takes about
# half an hour and 15 GB, and after that only what changed is built again.
# rustc64-test runs it there (scripts/rustc-test.sh): rustc -vV, and
# TheTaaJ's own taajfs crate compiled for x86_64-unknown-none against the
# release's core and alloc, the rlib the host's rustc 1.100.0's byte for
# byte. The host's is rustup's (rustup toolchain install 1.100.0 --target
# x86_64-unknown-none --profile minimal).
RUSTC_TAAJ    = host-tools/rustc-1.100.0/build/x86_64-unknown-taaj/stage2/bin/rustc
RUSTC64_LOG   = $(BUILD_DIR)/rustc64.log
.PHONY: rustc64 rustc64-test
# cxx-shared64 (libc.so, libunwind.so; libc-shared64's library_note.o and
# libc_nonshared.a): what x.py links the compiler's proc-macros for the
# target with (k261-macros-2; build-rustc.sh's step c).
rustc64: cxx64 cxx-shared64 host-llvm
ifeq ($(HAVE_CC),yes)
	@nice -n 19 tools/build-rustc.sh x86_64
else
	@echo "FAIL: rustc for TheTaaJ needs clang and lld (sudo apt install clang lld)"; exit 1
endif

# rustc for AArch64 TheTaaJ (rustc-aarch64-1): the same release and
# tree, its std, LLVM and stage 2 for aarch64-unknown-taaj.
# aarch64-rustc-test runs it there as rustc64-test does, under TCG.
RUSTC_TAAJ_A64 = host-tools/rustc-1.100.0/build/aarch64-unknown-taaj/stage2/bin/rustc
RUSTC_A64_LOG  = $(BUILD_DIR)/aarch64/rustc.log
.PHONY: rustc-aarch64 aarch64-rustc-test
rustc-aarch64: cprogs-aarch64 cxx-aarch64 cxx-shared-aarch64 host-llvm
ifeq ($(HAVE_CC),yes)
	@nice -n 19 tools/build-rustc.sh aarch64
else
	@echo "FAIL: rustc for TheTaaJ needs clang and lld (sudo apt install clang lld)"; exit 1
endif

aarch64-rustc-test: kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs rustc-aarch64
ifeq ($(HAVE_A64),yes)
	@tools/build-rustc.sh check-libs aarch64
	@mkdir -p $(BUILD_DIR)/aarch64
	$(call make-test-disk-from,$(RUSTC_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),98304)
	$(call sign-disk-for,$(RUSTC_A64_LOG).disk,rustc=$(RUSTC_TAAJ_A64))
	@ARCH=aarch64 TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/rustc-test.sh $(KERNEL_A64_IMAGE) $(RUSTC_A64_LOG).disk $(RUSTC_A64_LOG) $(RUSTC_TAAJ_A64)
	@echo "aarch64-rustc-test passed"
else
	@echo "qemu-system-aarch64, llvm-objcopy, clang or lld not found: the AArch64 rustc boot is not run"
endif

# Both rustc boots' disks: 384 MiB (98304 blocks) since night-c1 - at 320
# MiB rustc64-test's started with 11996 of 81920 blocks free (14.6%).
rustc64-test: iso64 cprogs64 tfstool-rs rustc64
	@tools/build-rustc.sh check-libs
	$(call make-test-disk,$(RUSTC64_LOG).disk,98304)
	$(call sign-disk-for,$(RUSTC64_LOG).disk,rustc=$(RUSTC_TAAJ))
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/rustc-test.sh $(ISO64_IMG) $(RUSTC64_LOG).disk $(RUSTC64_LOG) $(RUSTC_TAAJ)
	@echo "rustc64-test passed"

# Rust proc-macros on TheTaaJ (k261-macros-2, K261): rustc as a dynamic
# program (tools/build-rustc-dynamic.sh: `make rustc-dynamic64`, about
# an hour, 5.4 GB of host-tools/rustc-1.100.0/build-dyn), and the test:
# rustc compiles a derive into an unsigned proc-macro and loads it into
# itself through build-code (its manifest's), the program using it runs;
# without build-code, refused (scripts/procmacro-test.sh). lld for
# TheTaaJ from `make llvm64`, or PROCMACRO_LLD from another tree. A
# proc-macro has std inside it (rustc links its std statically unless
# -C prefer-dynamic), so needs libc.so and libunwind.so only. A 576 MiB
# disk: rustc 161 MiB, std 114 (rlibs and their metadata), lld 51.
RUSTC_DYN_DIR  = host-tools/rustc-1.100.0/build-dyn
RUSTC_DYN      = $(RUSTC_DYN_DIR)/x86_64-unknown-taaj/stage2/bin/rustc
# std for it: what x.py's stamp lists (the sysroot's directory holds
# the compiler's own crates too).
RUSTC_DYN_STAMP = $(RUSTC_DYN_DIR)/x86_64-unknown-linux-gnu/stage1-std/x86_64-unknown-taaj/dist/.libstd-stamp
RUSTC_DYN_STD  = $(BUILD_DIR)/procmacro/std
PROCMACRO_LLD ?= $(LLVM_X86_DIR)/bin/lld
PROCMACRO64_LOG = $(BUILD_DIR)/procmacro64.log
PROCMACRO_LIB  = $(BUILD_DIR)/procmacro/lib
.PHONY: rustc-dynamic64
rustc-dynamic64: libc-shared64 cxx-package64
	@sh tools/build-rustc.sh
	@tools/build-rustc-dynamic.sh
# What both proc-macro boots put on their disks: std's files, and what
# programs and libraries are linked with.
.PHONY: procmacro-files
procmacro-files: iso64 cprogs64 libc-shared64 tfstool-rs cxx-package64
	@[ -x $(RUSTC_DYN) ] || { echo "FAIL: no $(RUSTC_DYN) (make rustc-dynamic64)" >&2; exit 1; }
	@rm -rf $(RUSTC_DYN_STD) && mkdir -p $(PROCMACRO_LIB) $(RUSTC_DYN_STD)
	@tr '\0' '\n' < $(RUSTC_DYN_STAMP) | sed 's/^[a-z]//' | xargs cp -f -t $(RUSTC_DYN_STD)
	@cp -f $(C_BIN)/libc.a user/cxx.ld $(C_BIN)/libc.so $(C_BIN)/libc_nonshared.a $(C_BIN)/pic/library_note.o $(CXX_X86_DIR)/shared/libunwind.so $(PROCMACRO_LIB)/
	@$(LLVM_AR) rcs $(PROCMACRO_LIB)/libunwind.a.new $(CXX_X86_DIR)/obj/unwind/*.o && mv -f $(PROCMACRO_LIB)/libunwind.a.new $(PROCMACRO_LIB)/libunwind.a
	@for l in m rt pthread util dl; do [ -f $(PROCMACRO_LIB)/lib$$l.a ] || $(LLVM_AR) rc $(PROCMACRO_LIB)/lib$$l.a; done
procmacro64-test: TEST_LIBC_PACKAGE = yes
procmacro64-test: procmacro-files
	$(call make-test-disk,$(PROCMACRO64_LOG).disk,147456)
	$(call put-store-package,$(PROCMACRO64_LOG).disk,$(LIBUNWIND_PKG_X86),libunwind)
	$(call put-store-package,$(PROCMACRO64_LOG).disk,$(LIBCXX_PKG_X86),libc++)
	$(call sign-disk-for,$(PROCMACRO64_LOG).disk,rustc=$(RUSTC_DYN))
	@TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/procmacro-test.sh $(ISO64_IMG) $(PROCMACRO64_LOG).disk $(PROCMACRO64_LOG) \
	    $(RUSTC_DYN) $(RUSTC_DYN_STD) $(PROCMACRO_LLD) $(PROCMACRO_LIB)
	@echo "procmacro64-test passed"

# cargo with proc-macros (k261-cargo-1, the user's choice: cargo carries
# build-code and hands it to the rustc it starts alone): procmacro64-test's
# disk and steps, and cargo (make cargo64; signed, run by name, its
# manifest says `carries build-code`) building a derive crate - whose
# build script's own rustc is refused the macro - and serde with its
# derive from a local mirror (tools/cargo-mirror.py of the release's
# vendored crates); then cargo with nothing to carry, refused. 768 MiB:
# cargo, the mirror and two projects' target/ more.
CARGO_PROCMACRO64_LOG = $(BUILD_DIR)/cargo-procmacro64.log
.PHONY: cargo-procmacro64-test
cargo-procmacro64-test: TEST_LIBC_PACKAGE = yes
cargo-procmacro64-test: procmacro-files cargo64
	$(call make-test-disk,$(CARGO_PROCMACRO64_LOG).disk,196608)
	$(call put-store-package,$(CARGO_PROCMACRO64_LOG).disk,$(LIBUNWIND_PKG_X86),libunwind)
	$(call put-store-package,$(CARGO_PROCMACRO64_LOG).disk,$(LIBCXX_PKG_X86),libc++)
	$(call sign-disk-for,$(CARGO_PROCMACRO64_LOG).disk,rustc=$(RUSTC_DYN) cargo=$(CARGO_DIR)/cargo)
	@TFSTOOL=$(TFSTOOL_RS) CARGO=$(CARGO_DIR)/cargo MIRROR_FROM=$(abspath $(CARGO_MIRROR_VENDOR)) \
	    $(KERNEL64_DIR)/scripts/procmacro-test.sh $(ISO64_IMG) $(CARGO_PROCMACRO64_LOG).disk $(CARGO_PROCMACRO64_LOG) \
	    $(RUSTC_DYN) $(RUSTC_DYN_STD) $(PROCMACRO_LLD) $(PROCMACRO_LIB)
	@echo "cargo-procmacro64-test passed"

# The same on AArch64 TheTaaJ, under TCG (k261-rest-1): rustc for
# aarch64-unknown-taaj as a dynamic program (`make rustc-dynamic-aarch64`:
# tools/build-rustc-dynamic.sh aarch64, beside x86_64's in build-dyn and
# sharing its host stage 1), the same init-enforced rule - init hands
# abi::startup::CODE, on a start asked with CARRY_CODE on
# carried.build-code's channel, only to the signed, dynamic /bin/rustc.
# aarch64-procmacro-test is procmacro64-test's steps there, and
# aarch64-cargo-procmacro-test cargo-procmacro64-test's (a derive crate,
# serde with serde_derive from the mirror); lld for AArch64 TheTaaJ from
# `make llvm-aarch64`, or PROCMACRO_A64_LLD from another tree.
RUSTC_DYN_A64       = $(RUSTC_DYN_DIR)/aarch64-unknown-taaj/stage2/bin/rustc
RUSTC_DYN_A64_STAMP = $(RUSTC_DYN_DIR)/x86_64-unknown-linux-gnu/stage1-std/aarch64-unknown-taaj/dist/.libstd-stamp
RUSTC_DYN_A64_STD   = $(BUILD_DIR)/procmacro-aarch64/std
PROCMACRO_A64_LIB   = $(BUILD_DIR)/procmacro-aarch64/lib
PROCMACRO_A64_LLD  ?= $(LLVM_A64_DIR)/bin/lld
PROCMACRO_A64_LOG   = $(BUILD_DIR)/aarch64/procmacro.log
CARGO_PROCMACRO_A64_LOG = $(BUILD_DIR)/aarch64/cargo-procmacro.log
.PHONY: rustc-dynamic-aarch64 procmacro-files-aarch64 aarch64-procmacro-test aarch64-cargo-procmacro-test
rustc-dynamic-aarch64: libc-shared-aarch64 cxx-package-aarch64
	@sh tools/build-rustc.sh
	@tools/build-rustc-dynamic.sh aarch64
procmacro-files-aarch64: kernel-aarch64 user-aarch64 cprogs-aarch64 libc-shared-aarch64 tfstool-rs cxx-package-aarch64
	@[ -x $(RUSTC_DYN_A64) ] || { echo "FAIL: no $(RUSTC_DYN_A64) (make rustc-dynamic-aarch64)" >&2; exit 1; }
	@mkdir -p $(BUILD_DIR)/aarch64
	@rm -rf $(RUSTC_DYN_A64_STD) && mkdir -p $(PROCMACRO_A64_LIB) $(RUSTC_DYN_A64_STD)
	@tr '\0' '\n' < $(RUSTC_DYN_A64_STAMP) | sed 's/^[a-z]//' | xargs cp -f -t $(RUSTC_DYN_A64_STD)
	@cp -f $(C_A64_BIN)/libc.a user/cxx.ld $(C_A64_BIN)/libc.so $(C_A64_BIN)/libc_nonshared.a $(C_A64_BIN)/pic/library_note.o $(CXX_A64_DIR)/shared/libunwind.so $(PROCMACRO_A64_LIB)/
	@$(LLVM_AR) rcs $(PROCMACRO_A64_LIB)/libunwind.a.new $(CXX_A64_DIR)/obj/unwind/*.o && mv -f $(PROCMACRO_A64_LIB)/libunwind.a.new $(PROCMACRO_A64_LIB)/libunwind.a
	@for l in m rt pthread util dl; do [ -f $(PROCMACRO_A64_LIB)/lib$$l.a ] || $(LLVM_AR) rc $(PROCMACRO_A64_LIB)/lib$$l.a; done
aarch64-procmacro-test aarch64-cargo-procmacro-test: TEST_LIBC_PACKAGE = yes
aarch64-procmacro-test: procmacro-files-aarch64
ifeq ($(HAVE_A64),yes)
	$(call make-test-disk-from,$(PROCMACRO_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),147456)
	$(call put-store-package,$(PROCMACRO_A64_LOG).disk,$(LIBUNWIND_PKG_A64),libunwind)
	$(call put-store-package,$(PROCMACRO_A64_LOG).disk,$(LIBCXX_PKG_A64),libc++)
	$(call sign-disk-for,$(PROCMACRO_A64_LOG).disk,rustc=$(RUSTC_DYN_A64))
	@ARCH=aarch64 TFSTOOL=$(TFSTOOL_RS) $(KERNEL64_DIR)/scripts/procmacro-test.sh $(KERNEL_A64_IMAGE) $(PROCMACRO_A64_LOG).disk $(PROCMACRO_A64_LOG) \
	    $(RUSTC_DYN_A64) $(RUSTC_DYN_A64_STD) $(PROCMACRO_A64_LLD) $(PROCMACRO_A64_LIB)
	@echo "aarch64-procmacro-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 proc-macro boot is not run"
endif
aarch64-cargo-procmacro-test: procmacro-files-aarch64 cargo-aarch64
ifeq ($(HAVE_A64),yes)
	$(call make-test-disk-from,$(CARGO_PROCMACRO_A64_LOG).disk,$(A64_USER_BIN),$(C_A64_BIN),196608)
	$(call put-store-package,$(CARGO_PROCMACRO_A64_LOG).disk,$(LIBUNWIND_PKG_A64),libunwind)
	$(call put-store-package,$(CARGO_PROCMACRO_A64_LOG).disk,$(LIBCXX_PKG_A64),libc++)
	$(call sign-disk-for,$(CARGO_PROCMACRO_A64_LOG).disk,rustc=$(RUSTC_DYN_A64) cargo=$(CARGO_A64_DIR)/cargo)
	@ARCH=aarch64 TFSTOOL=$(TFSTOOL_RS) CARGO=$(CARGO_A64_DIR)/cargo MIRROR_FROM=$(abspath $(CARGO_MIRROR_VENDOR)) \
	    $(KERNEL64_DIR)/scripts/procmacro-test.sh $(KERNEL_A64_IMAGE) $(CARGO_PROCMACRO_A64_LOG).disk $(CARGO_PROCMACRO_A64_LOG) \
	    $(RUSTC_DYN_A64) $(RUSTC_DYN_A64_STD) $(PROCMACRO_A64_LLD) $(PROCMACRO_A64_LIB)
	@echo "aarch64-cargo-procmacro-test passed"
else
	@echo "qemu-system-aarch64 or llvm-objcopy not found: the AArch64 cargo proc-macro boot is not run"
endif

# Every layer: host unit tests, a normal boot (BIOS and UEFI) with its
# self-tests, the fault boots, and the AArch64 kernel.
#
# In two steps. First everything the tests share is built, one thing
# after another (two builds of one crate at once only wait for each
# other, and an error is easier to read alone). Then the tests (TEST_JOBS
# of them) run side by side: each writes its own logs and builds whatever only
# it needs in a directory of its own. What keeps that honest is not
# TEST_JOBS but the boot slots (kernel/kernel64/scripts/boot-slots.sh):
# however many tests are running, no more emulated CPUs run at once
# than the host has CPUs for - the boots are timed, and an emulator
# short of CPU fails them for no fault of the kernel's.
#
# The parts are listed longest first - make starts them in this order -
# so the boots that take minutes (the typed sessions, clang) are not
# left to begin when the short ones are done (journal entry 080). That is
# the first run's order only: after it, tools/test64.sh orders them by
# their times in the last run (build/test64-times), longest first.
#
#   make test64 TEST_JOBS=1         one test after another, as before
#   TAAJ_BOOT_SLOTS=4 make test64   as if the host had 5 CPUs
TEST_JOBS ?= 12
TEST64_PARTS = \
	idl-check \
	boot64-test \
	boot64-uefi-test \
	uefi-menu64-test \
	bios-menu64-test \
	secureboot64-test \
	crashrec64-test \
	crashwords64-test \
	crashstop64-test \
	netdebug64-test \
	netdebug-cards64-test \
	la57-64-test \
	numa64-test \
	aarch64-numa-test \
	uefi-place64-test \
	ahci64-test \
	nvme64-test \
	sdhci64-test \
	iommu64-test \
	iommu64-amd-test \
	intremap64-test \
	install64-test \
	installer-gui64-test \
	ab64-test \
	audio64-test \
	audioextra64-test \
	usbaudio64-test \
	audioswitch64-test \
	speech64-test \
	video64-test \
	paint64-test \
	contacts64-test \
	pdf64-test \
	chooser64-test \
	chooser-view64-test \
	chooser-media64-test \
	aarch64-sound-test \
	kill64-test \
	power64-test \
	prt64-test \
	log64-test \
	logspace64-test \
	aarch64-log-test \
	aarch64-longnames-test \
	aarch64-trimdisk-test \
	aarch64-fstools-test \
	aarch64-wakeparts-test \
	top64-test \
	cpupower64-test \
	hibernate64-test \
	hibernate-user64-test \
	hibernate64-uefi-test \
	aarch64-top-test \
	sysinfo64-test \
	aarch64-sysinfo-test \
	thermal64-test \
	platform64-test \
	screenoff64-test \
	quickboot64-test \
	volumekept64-test \
	suspend64-test \
	trace64-test \
	aarch64-trace-test \
	profile64-test \
	aarch64-profile-test \
	debug64-test \
	debugwait64-test \
	aarch64-debugwait-test \
	debugserver64-test \
	lldb64-test \
	aarch64-lldb-test \
	sysrq64-test \
	aarch64-power-test \
	aarch64-keys-test \
	clang64-test \
	rustc64-test \
	llvm64-test \
	$(TEST64_A64_TOOL_PARTS) \
	$(TEST64_MESA_PARTS) \
	aarch64-tcc-test \
	tcc64-test \
	nasm64-test \
	aarch64-nasm-test \
	ninja64-test \
	aarch64-ninja-test \
	cmake64-test \
	aarch64-cmake-test \
	cmake-cxx64-test \
	aarch64-cmake-cxx-test \
	git64-test \
	aarch64-git-test \
	git-ssh64-test \
	aarch64-git-ssh-test \
	paths-check \
	cwindow64-test \
	clipboard64-test \
	netsurf64-test \
	netsurf-window64-test \
	netsurf-web64-test \
	$(TEST64_SC_PARTS) \
	$(TEST64_WG_PARTS) \
	$(TEST64_DOCREAD_PARTS) \
	video-codecs64-test \
	vplay-run64-test \
	aarch64-video-codecs-test \
	make64-test \
	aarch64-make-test \
	libmake64-test \
	aarch64-libmake-test \
	kernel64-test \
	fatcheck \
	ext4check \
	ntfscheck \
	coverage \
	$(BIGENDIAN_PARTS) \
	unsafe-check \
	crypto-ct-test \
	fuzz64-test \
	aarch64-fuzz-test \
	escape64-test \
	aarch64-escape-test \
	race64-test \
	aarch64-race-test \
	portrace64-test \
	aarch64-portrace-test \
	raceescape64-test \
	aarch64-raceescape-test \
	viewescape64-test \
	aarch64-viewescape-test \
	keyescape64-test \
	aarch64-keyescape-test \
	settingsescape64-test \
	aarch64-settingsescape-test \
	displayescape64-test \
	aarch64-displayescape-test \
	smp64-test \
	big64-test \
	stage2-test \
	$(FAULT64_PARTS) \
	protect64-test \
	crash64-test \
	hang64-test \
	aarch64-hang-test \
	gdb64-test \
	aarch64-test \
	aarch64-uefi-test \
	aarch64-menu-test \
	aarch64-secureboot-test \
	aarch64-crashrec-test \
	riscv64-test \
	riscv64-disk-test \
	riscv64-pci-test \
	riscv64-noncoherent-test \
	riscv64-net-test \
	riscv64-netdebug-test \
	net64-test \
	virtio-modern64-test \
	$(E1000_64_PARTS) \
	$(IGB_64_PARTS) \
	idle64-test \
	usb64-test \
	ehci64-test \
	net-usb64-test \
	bt-sim64-test \
	settingsnet64-test \
	netkeep64-test \
	manydev64-test \
	inithang64-test \
	stick64-test \
	stickinstall64-test \
	satainstall64-test \
	handtest64-test \
	diskfail64-test \
	usbtwo64-test \
	gpt64-test \
	aarch64-net-test \
	aarch64-netdebug-test \
	aarch64-pci-test \
	aarch64-noncoherent-test \
	aarch64-its-test \
	aarch64-cpuoff-test \
	aarch64-smmu-test \
	swap64-test \
	heapswap64-test \
	swaplimit64-test \
	jit64-test \
	memmanager64-test \
	paged64-test \
	pagerrestart64-test \
	aarch64-paged-test \
	dynpaged64-test \
	aarch64-dynpaged-test \
	keyring64-test \
	aarch64-keyring-test \
	tpm64-test \
	keyringtpm64-test \
	tpmupdate64-test \
	users64-test \
	crypt-root64-test \
	crypt-restart64-test \
	aarch64-crypt-restart-test \
	stall64-test \
	aarch64-stall-test \
	std64-test \
	aarch64-std-test \
	route64-test \
	devmgr64-test \
	netinfo64-test \
	aarch64-netinfo-test \
	lossy64-test \
	netstress64-test \
	aarch64-lossy-test \
	aarch64-route-test \
	aarch64-swap-test \
	aarch64-heapswap-test \
	aarch64-swaplimit-test \
	aarch64-jit-test \
	aarch64-memmanager-test \
	aarch64-e1000-test \
	aarch64-igb-test \
	ip64-test \
	firewall64-test \
	dhcp64-test \
	aarch64-ip-test \
	tcp64-test \
	aarch64-tcp-test \
	tls64-test \
	aarch64-tls-test \
	ssh64-test \
	aarch64-ssh-test \
	sshd64-test \
	aarch64-sshd-test \
	smb64-test \
	hwcrypto64-test \
	aarch64-hwcrypto-test \
	ipv6-64-test \
	aarch64-ipv6-test \
	mnt64-test \
	mntusb64-test \
	aarch64-mnt-test \
	netbench64-test \
	http64-test \
	aarch64-http-test \
	screen64-test \
	monitors64-test \
	discard64-test \
	tfscrypt64-test \
	aarch64-tfscrypt-test \
	snapshot64-test \
	aarch64-snapshot-test \
	backup64-test \
	shrink64-test \
	aarch64-shrink-test \
	trimdisk64-test \
	scrub64-test \
	longnames64-test \
	fstools64-test \
	mode64-test \
	aarch64-screen-test \
	gui64-test \
	aarch64-gui-test \
	aarch64-touch-test \
	browse64-test \
	deskbench64-test \
	edit64-test \
	aarch64-edit-test \
	languages64-test \
	aarch64-languages-test \
	lang64-test \
	cxx64-test \
	aarch64-cxx-test \
	pipe64-test \
	aarch64-pipe-test \
	imaged64-test \
	aarch64-imaged-test \
	jobs64-test \
	aarch64-jobs-test \
	jobcheck64-test \
	aarch64-jobcheck-test \
	thread64-test \
	schedbench64-test \
	ipcbench64-test \
	ipcparts64-test \
	wakeparts64-test \
	fsbench64-test \
	attrs64-test \
	query64-test \
	live64-test \
	tools64-test \
	watch64-test \
	packages64-test \
	repo64-test \
	update64-test \
	appstore64-test \
	conformance64-test \
	aarch64-conformance-test \
	aarch64-thread-test \
	bigmem64-test \
	aarch64-bigmem-test \
	basics64-test \
	aarch64-basics-test \
	eintr64-test \
	aarch64-eintr-test \
	shm64-test \
	aarch64-shm-test \
	libcports64-test \
	aarch64-libcports-test \
	pass64-test \
	aarch64-pass-test \
	ground64-test \
	aarch64-ground-test \
	vector64-test \
	tlbstress64-test \
	ground2-64-test \
	aarch64-ground2-test \
	handles64-test \
	aarch64-handles-test \
	times64-test \
	aarch64-times-test \
	pages64-test \
	aarch64-pages-test

# The steps are in tools/test64.sh: a failing part does not stop the
# others (smp64-test included), and what failed is written down for
# make test64-again, which runs only that (journal entry 137).
test64:
	@$(if $(TEST64_MESA_X86),,echo "test64: mesa64-test skipped: Mesa is not built (make mesa64, or TEST64_MESA=yes)")
	@$(if $(TEST64_MESA_A64),,echo "test64: aarch64-mesa-test skipped: Mesa for AArch64 is not built (make mesa-aarch64, or TEST64_MESA=yes)")
	@$(if $(TEST64_A64_LLVM),,echo "test64: aarch64-clang-test and aarch64-llvm-test skipped: LLVM for AArch64 is not built (make llvm-aarch64, or TEST64_A64_TOOLS=yes)")
	@$(if $(TEST64_A64_RUSTC),,echo "test64: aarch64-rustc-test skipped: rustc for AArch64 is not built (make rustc-aarch64, or TEST64_A64_TOOLS=yes)")
	@$(if $(TEST64_SC_X86),,echo "test64: sc64-test skipped: sc is not built (make sc64, or TEST64_SC=yes)")
	@$(if $(TEST64_WG_X86),,echo "test64: wordgrinder64-test skipped: WordGrinder is not built (make wordgrinder64, or TEST64_WG=yes)")
	@$(if $(TEST64_DOCREAD_X86),,echo "test64: docread64-test skipped: docread is not built (make docread64, or TEST64_DOCREAD=yes)")
	@MAKE="$(MAKE)" TEST_JOBS="$(TEST_JOBS)" TEST64_SHARED="$(TEST64_SHARED)" TEST64_PARTS="$(TEST64_PARTS)" sh tools/test64.sh

test64-again:
	@MAKE="$(MAKE)" TEST_JOBS="$(TEST_JOBS)" TEST64_SHARED="$(TEST64_SHARED)" TEST64_PARTS="$(TEST64_PARTS)" sh tools/test64.sh again

# Parts run again and again, to find the flaky ones (J95, tools/repeat.py):
#   make repeat PARTS="crash64-test aarch64-thread-test" TIMES=20
# build/repeat/report.md has each part's rate and its first failure.
.PHONY: repeat
repeat:
	@MAKE="$(MAKE)" TEST_JOBS="$(TEST_JOBS)" TEST64_SHARED="$(TEST64_SHARED)" TEST64_PARTS="$(TEST64_PARTS)" PARTS="$(PARTS)" TIMES="$(TIMES)" python3 tools/repeat.py

# What test64-shared builds is then not built again: the second step is
# told it is up to date (make -o). Most of it is .PHONY, so make would
# otherwise run it again before each part that names it - relinking
# LLVM's tools every time - and a part waiting for that is not started:
# make fills its TEST_JOBS with the parts that are ready, and the long
# AArch64 parts, needing llvm-aarch64, began last (journal entry 117).
# A part run alone (make clang64-test) still builds what it needs.
#
# smp64-test runs alone before the others, about 17 s. Its 20-CPU boot
# needs 20 boot slots at once, and the typed boots wait for it (entry
# 108); with every part ready at once, it found the slots taken and the
# typed boots started 3 minutes late (journal entry 117).
# LLVM 23 and rustc for AArch64 (J110): aarch64-clang-test and
# aarch64-llvm-test (LLVM, built here once with llvm64) and
# aarch64-rustc-test - out of test64 from 2026-12-05 (the user's choice:
# x86_64 first, for rustc) until j110-1. Their first build is hours:
# LLVM about one at LLVM_JOBS=3 (1.1 GB in build/llvm), rustc two (its
# tree, host-tools/rustc-1.100.0, is shared with x86_64's: 12 GB for
# both). So test64 runs them only where they are built already, and says
# so where not - a machine without the room or the time still gets the
# rest (MaK-WSL's 470); they then build only what changed.
# TEST64_A64_TOOLS=yes builds and runs them anyway, =no leaves them out.
TEST64_A64_TOOLS ?= auto
TEST64_A64_LLVM = $(if $(filter yes,$(TEST64_A64_TOOLS)),yes,$(if $(filter auto,$(TEST64_A64_TOOLS)),$(if $(wildcard $(LLVM_A64_DIR)/bin/clang),yes)))
TEST64_A64_RUSTC = $(if $(filter yes,$(TEST64_A64_TOOLS)),yes,$(if $(filter auto,$(TEST64_A64_TOOLS)),$(if $(wildcard $(RUSTC_TAAJ_A64)),yes)))
TEST64_A64_TOOL_PARTS = $(if $(TEST64_A64_LLVM),aarch64-clang-test aarch64-llvm-test) $(if $(TEST64_A64_RUSTC),aarch64-rustc-test)
# Mesa's boots (mesa-2), the same way: run where Mesa is built already
# (a first build is 4-17 minutes per machine, and ~900 MB each); then
# only what changed is built. TEST64_MESA=yes builds and runs them
# anyway, =no leaves them out.
TEST64_MESA ?= auto
TEST64_MESA_X86 = $(if $(filter yes,$(TEST64_MESA)),yes,$(if $(filter auto,$(TEST64_MESA)),$(if $(wildcard $(MESA_X86_DIR)/osmesa-test),yes)))
TEST64_MESA_A64 = $(if $(filter yes,$(TEST64_MESA)),yes,$(if $(filter auto,$(TEST64_MESA)),$(if $(wildcard $(MESA_A64_DIR)/osmesa-test),yes)))
# llvmpipe64-test with them where Mesa is built with LLVM (MESA_LLVM_ON:
# auto, where LLVM's JIT and glslang are built already).
TEST64_MESA_LLVM = $(if $(TEST64_MESA_X86),$(MESA_LLVM_ON))
TEST64_MESA_PARTS = $(if $(TEST64_MESA_X86),mesa64-test) $(if $(TEST64_MESA_LLVM),llvmpipe64-test) $(if $(TEST64_MESA_A64),aarch64-mesa-test)
# sc's boot (office-1), the same way: run where sc is built already
# (make sc64: it downloads sc's and PDCursesMod's releases), and said
# where not. Its build is seconds, so TEST64_SC=yes builds and runs it
# anyway; =no leaves it out. sc64 and sc-host are then built in the
# shared step (TEST64_SHARED), as mesa64 is on the mesa branches.
TEST64_SC ?= auto
TEST64_SC_X86 = $(if $(filter yes,$(TEST64_SC)),yes,$(if $(filter auto,$(TEST64_SC)),$(if $(wildcard $(SC_X86_DIR)/sc),yes)))
TEST64_SC_PARTS = $(if $(TEST64_SC_X86),sc64-test)
# WordGrinder's boot (office-wg-1), as sc's: where it is built already
# (make wordgrinder64 downloads its release), TEST64_WG=yes to build and
# run it anyway (seconds), =no to leave it out.
TEST64_WG ?= auto
TEST64_WG_X86 = $(if $(filter yes,$(TEST64_WG)),yes,$(if $(filter auto,$(TEST64_WG)),$(if $(wildcard $(WG_X86_DIR)/wordgrinder),yes)))
TEST64_WG_PARTS = $(if $(TEST64_WG_X86),wordgrinder64-test)
# docread's boot (office-docread-1), as WordGrinder's: where built already
# (make docread64 downloads expat and zlib's release), TEST64_DOCREAD=yes
# to build and run it anyway (seconds), =no to leave it out.
TEST64_DOCREAD ?= auto
TEST64_DOCREAD_X86 = $(if $(filter yes,$(TEST64_DOCREAD)),yes,$(if $(filter auto,$(TEST64_DOCREAD)),$(if $(wildcard $(DOCREAD_X86_DIR)/docread),yes)))
TEST64_DOCREAD_PARTS = $(if $(TEST64_DOCREAD_X86),docread64-test)
# RISC-V's kernel and disk (rv-tests-1, K169): built here, once, for
# riscv64-test, riscv64-disk-test, riscv64-pci-test, riscv64-net-test and
# riscv64-netdebug-test.
# libc.so and its package too: imaged64, dynpaged64, imaged-restart64 and
# clang64 need them, and so does vplay-run64's run-disk; built by those
# parts at once, one's llvm-objcopy read the object another was writing
# (stack-night-1's test64). Once built here, build-libc-so.sh finds
# libc.so up to date in the parts' sub-makes. Not host-ffmpeg: a
# download it cannot make would stop every part, not two;
# tools/host-ffmpeg.sh takes its own lock and looks again under it.
TEST64_SHARED = build-bootloader user64 mkiso iso64 cprogs64 libc-shared64 libc-package64 tfstool-rs uefi-loader user-aarch64 cprogs-aarch64 kernel-aarch64 aarch64-esp tcc64 tcc-aarch64 cxx64 cxx-aarch64 llvm64 $(if $(TEST64_A64_LLVM),llvm-aarch64) pdpmake64 pdpmake-aarch64 kernel-riscv64 riscv64-disk $(if $(TEST64_MESA_X86),mesa64) $(if $(TEST64_MESA_LLVM),llvmjit64) $(if $(TEST64_MESA_A64),mesa-aarch64) $(if $(TEST64_SC_X86),sc64 sc-host) $(if $(TEST64_WG_X86),wordgrinder64 wordgrinder-host) $(if $(TEST64_DOCREAD_X86),docread64)

test64-shared: $(TEST64_SHARED)

test64-parts: $(TEST64_PARTS)

# The list of parts, for tools/race-hunt.sh (TEST64_PARTS is one part per
# line, so a script can't read it with sed).
test64-list:
	@echo $(TEST64_PARTS)

# Clean everything
clean:
	@echo "Cleaning bootloader..."
	$(MAKE) -C $(BOOTLOADER_DIR) clean
	@echo "Cleaning kernel..."
	$(MAKE) -C $(KERNEL_DIR) clean
	@echo "Cleaning build directory..."
	rm -rf $(BUILD_DIR)
	rm -rf $(ISO_DIR)