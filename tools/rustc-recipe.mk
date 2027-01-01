# rustc-recipe.mk - R5's shape (J22): rustc driven by make, crate by
# crate in dependency order, with no cargo. Run by
# tools/rustc-recipe-check.sh (make rustc-recipe-check), which builds the
# same crates with cargo and compares the programs.
#
#   make -f tools/rustc-recipe.mk OUT=DIR [RUSTC=rustc] [ROOT=$(CURDIR)]
#
# Each crate: NAME_SRC (its root file), NAME_DIR (where rustc runs, as
# cargo runs it: the package's directory), NAME_TYPE (lib or bin),
# NAME_EDITION and NAME_DEPS (crates of this file it uses, by --extern).
# The flags are cargo's for a release build (`cargo build --release -v`
# says them): -C opt-level=3, -C embed-bitcode=no, -C strip=debuginfo,
# the tree's .cargo/config.toml's -L. What cargo adds that this does not:
# -C metadata and -C extra-filename, hashes of its own making. They go
# into the symbols' names, so the programs differ in their symbol tables
# and the build id ld computes over them, and nowhere else; the check
# compares the rest. A path dependency's root is given absolute, as cargo
# gives one outside its workspace: the path is in the program's panic
# messages.
#
# Today: tools/esptool and the FAT crate it uses (TheTaaJ's own code, no
# crates.io). R5's whole recipe - every crate and program, both CPUs -
# was not made: J22 became cargo on TheTaaJ (mail 343; entries 1150,
# 1151), and that builds TheTaaJ's kernel and programs to the host
# cargo's bytes.

RUSTC ?= rustc
ROOT  ?= $(CURDIR)
OUT   ?= $(ROOT)/build/rustc-recipe
# Absolute: rustc runs in each crate's own directory.
override OUT := $(abspath $(OUT))

CRATES = fat esptool

fat_SRC     = $(ROOT)/fat/src/lib.rs
fat_DIR     = $(ROOT)/fat
fat_TYPE    = lib
fat_EDITION = 2021
fat_DEPS    =

esptool_SRC     = src/main.rs
esptool_DIR     = $(ROOT)/tools/esptool
esptool_TYPE    = bin
esptool_EDITION = 2021
esptool_DEPS    = fat

FLAGS = -C opt-level=3 -C embed-bitcode=no -C strip=debuginfo -L native=../build/crypto-c/host

# out NAME: what rustc writes for NAME.
out = $(if $(filter lib,$($(1)_TYPE)),$(OUT)/lib$(1).rlib,$(OUT)/$(1))
# The crate's sources: its root's directory, every .rs (rustc's dep-info
# would be exact; this is enough to rebuild when one changes).
sources = $(shell find $(dir $(if $(filter /%,$($(1)_SRC)),$($(1)_SRC),$($(1)_DIR)/$($(1)_SRC))) -name '*.rs')

all: $(foreach c,$(CRATES),$(call out,$(c)))

define crate
$(call out,$(1)): $(call sources,$(1)) $(foreach d,$($(1)_DEPS),$(call out,$(d))) | $(OUT)
	cd $($(1)_DIR) && $(RUSTC) --crate-name $(1) --edition=$($(1)_EDITION) $($(1)_SRC) --crate-type $($(1)_TYPE) \
	    --emit=link $(FLAGS) -C metadata=$(1) --out-dir $(OUT) $(foreach d,$($(1)_DEPS),--extern $(d)=$(call out,$(d)))
endef
$(foreach c,$(CRATES),$(eval $(call crate,$(c))))

$(OUT):
	mkdir -p $@

# programs: each program's name and directory, a line each, then the
# crates (for the check).
programs:
	@$(foreach c,$(CRATES),$(if $(filter bin,$($(c)_TYPE)),echo "$(c) $($(c)_DIR)";))
	@echo "crates $(CRATES)"

.PHONY: all programs
