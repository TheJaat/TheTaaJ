# selfbuild-loader-vars.mk - read beside one of the bootloader's own
# Makefiles (make -s -C DIR -f Makefile -f THIS selfbuild-vars), it prints
# that Makefile's variables, each word on a line of its own after a
# "== NAME" line, for tools/selfbuild-loaders.py (selfbuild-3, J97 step
# 3). So the loaders' build TheTaaJ runs takes its flags and sources from
# TheBootloader's Makefiles themselves - a flag changed there changes the
# script - without TheBootloader knowing of it. A variable a directory's
# Makefile does not set prints as nothing.
.PHONY: selfbuild-vars
selfbuild-vars:
	@printf '%s\n' '== STAGE1_ASFLAGS' $(STAGE1_ASFLAGS) '== STAGE2_ASFLAGS' $(STAGE2_ASFLAGS) '== ARCH' $(ARCH) \
	    '== BOOT_COMMON_INCLUDE' $(BOOT_COMMON_INCLUDE) '== BOOT_STAGE1_INCLUDE' $(BOOT_STAGE1_INCLUDE) \
	    '== BOOT_STAGE2_ASM_INCLUDE' $(BOOT_STAGE2_ASM_INCLUDE) '== BOOT_STAGE2_C_INCLUDE' $(BOOT_STAGE2_C_INCLUDE) \
	    '== BOOT_STAGE2_C_STD_INCLUDE' $(BOOT_STAGE2_C_STD_INCLUDE) '== HEADERS' $(HEADERS) \
	    '== GCC_FLAGS' $(GCC_FLAGS) '== SRC' $(SRC) '== ASM_SRC' $(ASM_SRC) '== C_SRC' $(C_SRC) \
	    '== CFLAGS' $(CFLAGS) '== A64_CFLAGS' $(A64_CFLAGS) '== LDFLAGS' $(LDFLAGS) '== SOURCES' $(SOURCES) \
	    '== CC' $(CC) '== LINK' $(LINK) '== ASM' $(ASM)
