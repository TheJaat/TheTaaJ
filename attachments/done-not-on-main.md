# Work on the 19 batches that is not on main yet

From MaK-WSL, 2026-12-12; `night-b19` 9e334c0b against main 656febcd. Made by a
script. The first table is the one to search: every journal entry on the
batches that main does not have. "Items" are the numbers named near the
entry's start: the entry may finish one, do a part, or only mention it, so
read the entry. Branches outside the 19 batches are not here.

## By journal entry

| Entry | Title | Items |
|---|---|---|
| acpi-aml-1 | An AML interpreter: the firmware's tables read into a namespace, its methods run with a budget (acpi-aml-1) | - |
| ahci-4kn-1 | AHCI: 4Kn disks - sectors of 4096 bytes behind the block protocol's 512 (ahci-4kn-1: K9) | K9, K8 |
| ahci-4kn-iommu-resend | A queued begin_at resent at the client's memory, host-tested (ahci-4kn-iommu-resend) | K80, K9 |
| ahci-4kn-iommu | Track C's 4Kn AHCI with Track E's TRIM and IOMMU (ahci-4kn-iommu) | K9, J117, K27, K80 |
| ahci-alpm-1 | SATA links sleep when idle, as Linux's laptop default (ahci-alpm-1: K83's second device, ALPM) | K83 |
| ahci-ncq-log-1 | AHCI: NCQ's error log - only the failed command fails, the others are sent again (ahci-ncq-log-1: K9) | K9 |
| ahci-ports-1 | Every disk on an AHCI controller found, and each started on its own port (ahci-ports-1: K9's "more than one disk", step 1) | K9, K167 |
| ahci-ports-2 | The ahci driver serves every disk on its controller (ahci-ports-2: K9's "more than one disk", step 2) | K9 |
| ahci-ports-3 | init offers the installer's free names to a SATA system disk's controller (ahci-ports-3: K9's "more than one disk", step 3) | K9 |
| amdvi-ir-1 | AMD-Vi interrupt remapping (K27) | K27 |
| battery-1 | The battery and the AC adapter (battery-1: K17, K246) | K17, K246 |
| battery-2 | The shell's `battery`: the BATTERY request on power's protocol (battery-2: K17) | K17 |
| blk-discard-1 | DISCARD in the block protocol: TRIM through virtio-blk, NVMe and AHCI (blk-discard-1, for J117) | J117 |
| blk-pin-1 | A modern virtio disk on its pin, through its ISR structure (blk-pin-1, K14) | K14 |
| browse-plan-1 | browse-plan-1: browse's next steps, planned (K235) | K235 |
| bt-1 | Bluetooth's HCI over USB: commands, events, a controller started, devices found (bt-1: K219's first step) | K219 |
| bt-2 | Bluetooth radios driven: usbbt, the usb bus handing them over, L2CAP's basics (bt-2: K219's second step) | K219, K78 |
| bt-3 | bt-3: Bluetooth split in two - usbbt the transport, btd the host; ACL data over USB | K219 |
| bt-4 | bt-4: L2CAP's state machines in btd, the host's defaults, the `bluetooth` protocol and `bt` | K219 |
| bt-adv-1 | bt-adv-1: what a search finds - bounded, discoverable only, names safe to show, kinds named | K219 |
| bt-sdp-1 | bt-sdp-1: SDP read strictly - a classic HID device's record, and a fuzz target | K219 |
| cargo-1 | cargo on TheTaaJ (cargo-1) | K261, J21, J22 |
| cat-stall-1 | The next stall leaves evidence (cat-stall-1, K?-cat-stall) | - |
| cat-stall-2 | AArch64's typed boots leave evidence too (cat-stall-2, K?-cat-stall) | - |
| cat-stall-3 | A typed line no longer lost when its program ends first (cat-stall-3, K?-cat-stall) | J85 |
| chooser-1 | NNN - chooser-1: a file chooser for every application (K279) | K279 |
| chooser-edit-1 | chooser-edit-1: the editor on the file chooser (K279's rest, for `edit`) | K279 |
| chooser-media-1 | NNN - chooser-media-1: `player` and `video` through the file chooser (K279's rest) | K279 |
| chooser-view-1 | NNN - chooser-view-1: `view` through the file chooser (K279's rest) | K279 |
| clib-count-1 | Every clib run adds up to the same whole (clib-count-1) | - |
| cmake-1 | CMake on TheTaaJ (cmake-1) | K263 |
| console-fast-1 | Kernel lines no longer wait for the serial port (console-fast-1) | - |
| copies-1 | A copy of every metadata block, and mending from it (copies-1) | J116 |
| copies-2 | A scrub on TheTaaJ: the file service reads every metadata block with its copy, and mends (copies-2) | J116 |
| cp-big-1 | A big copy in few commits (cp-big-1) | J71 |
| cp-big-2 | A big read in few requests (cp-big-2) | - |
| cpu-notify-1 | The firmware's processor Notifys acted on, and the Notify list no longer grows (cpu-notify-1: K157) | K157 |
| cst-1 | The processors' idle states read from the firmware (cst-1: K157's first step) | K157 |
| dbc-1 | USB 3's debug port: the xHCI Debug Capability, host-tested (dbc-1: K226's first part) | K226 |
| debug-1 | Ctrl+Alt+SysRq: the kernel's state on the serial line (debug-1: K222; K224 asked of TheJat-WSL) | K222, K224 |
| desktop-10 | desktop-10: window shadows (K231) | K231 |
| desktop-11 | desktop-11: pointer moves for windows that ask (any-motion, hover) | - |
| desktop-12 | desktop-12: the panel menu's search (K233's search launcher) | K233, K119 |
| desktop-13 | desktop-13: a wallpaper (K231) | K231, J58 |
| desktop-14 | desktop-14: drag and drop (K233) | K233, J58 |
| desktop-15 | desktop-15: the Super key, and snapping by keys (K233) | K233 |
| desktop-16 | desktop-16: what a display restart lost - the wallpaper, and the windows' desktops (K231, K233) | K231, K233, K204 |
| desktop-17 | desktop-17: translucent windows (K231) | K231 |
| desktop-18 | desktop-18: window animations, and reduce motion (K231) | K231 |
| desktop-19 | desktop-19: the display's own state survives its restart, and kept windows draw again (K204's rest) | K204, K146 |
| devices-input-1 | Touchpads over I2C and webcams, read on the host (devices-input-1: the rest of K220) | K220 |
| devices-install | The installer: not built, and why | K12, K11, K134, J68 |
| devices-ops-renumber-power | Device op POWER made 9 (devices-ops-renumber-power) | - |
| devices-ops-renumber | Device op numbers made unique: ROUTE 10, PIN_AT_ROOT 11 (devices-ops-renumber) | - |
| devices-sd-1 | The SD card reader: SDHCI, and an SD card as a disk (devices-sd-1: K220's first part) | K220, K78 |
| devices-sd-2 | devices-sd-2: eMMC behind the SD host controller (K220) | K220 |
| devpower-1 | Device power states (devpower-1: K83) | K83, K158 |
| devpower-2 | Devices' ACPI power and wake around S3 (devpower-2: K83 with K18) | K83, K18 |
| df-1 | How full a volume is: SPACE, statvfs and df (df-1) | K227 |
| dmi-quirks-1 | Machine-keyed disk quirks: the machine's SMBIOS names reach the drivers, and Linux's remaining APST and LPM quirks (dmi-quirks-1:  | K83 |
| dns6-1 | IPv6's addresses, names of addresses, and DNS over TCP (dns6-1) | - |
| docs-quotes-1 | The book's quotes, in step with main again (docs-quotes-1) | J99 |
| ec-1 | The embedded controller (ec-1) | - |
| edit-1 | Find and replace in the editor (edit-1) | J49, K121 |
| edit-2 | Smart case in the editor's find and replace (edit-2) | - |
| edit-3 | The editor opened at a place, and Ctrl+click on `file:line` (edit-3) | K274 |
| edit-4 | Indentation in the editor (edit-4) | - |
| edit-5 | Home to the text, Backspace a stop (edit-5) | - |
| edit-6 | Words for edit's keys (edit-6) | - |
| edit-7 | Lines moved and copied with Alt (edit-7) | - |
| edit-8 | Find and replace with patterns, in linear time (edit-8) | - |
| edit-9 | Patterns: a work budget, and Unicode (edit-9) | K45, J57 |
| exfat-1 | exFAT, read only (exfat-1) | J119 |
| exfat-2 | exFAT at /mnt, read only (exfat-2) | J119 |
| exfat-3 | exFAT written (exfat-3) | J119 |
| ext4-1 | ext4, read only (ext4-1) | J119 |
| ext4-2 | An unclean ext4, read through its journal in memory (ext4-2) | - |
| fat-case-1 | FAT's names are one name in any case, past ASCII too (fat-case-1) | - |
| fat-short-1 | Short names past ASCII in code page 437 (fat-short-1) | - |
| focus-check-1 | The gui test waits for what comes after its keys, not for what came before (focus-check-1) | K116 |
| fread-big-1 | C's big reads in few requests (fread-big-1) | - |
| fs-suspend-1 | The file service holds a suspend until its data is safe (fs-suspend-1) | K158 |
| fstools-1 | TRIM, quotas and growth on TheTaaJ (fstools-1) | - |
| gfx-bochs-1 | The screen's mode changed: QEMU's standard VGA (gfx-bochs-1: K217's first modesetting driver) | K217 |
| gfx-intel-1 | Which display controller, and what the firmware left it (gfx-intel-1: K217's first step) | K217 |
| gpe-1 | General-purpose events by the SCI (gpe-1) | K15 |
| gpu-pin-1 | The virtio GPU ready for its pin, and the ISR's "not ours" (gpu-pin-1, K14) | K14 |
| gpu-pin-2 | The GPU's pin routed after it starts (gpu-pin-2, K14) | K14 |
| hibernate-key-1 | The hibernate key from the keyring: the image's version 3, and the lid's keyring run (hibernate-key-1: K245) | K245 |
| hosts-1 | /etc/hosts and localhost before DNS (hosts-1) | - |
| hub-suspend-1 | USB selective suspend behind hubs (hub-suspend-1: K83) | K83, U3, U0 |
| i219-1 | Intel's I219, step 1: which one, the ME's semaphore, the NVM read only (i219-1: K5) | K5 |
| idle-loop-1 | The idle loop enters the power service's idle states (idle-loop-1, K157 step 2, the scheduler's half) | K157, K72 |
| idle-states-1 | The kernel takes the CPUs' idle states from the power service (idle-states-1: K157 step 2, our half) | K157 |
| idle-stats-1 | The idle states' counters, through ENERGY_INFO's longer reply (idle-stats-1: K157) | K157, K247 |
| imaged-1 | The first imaged: "not dynamic" answered, a trivial image prepared and started, the rest refused with a reason (imaged-1, K216) | K216 |
| ime-3 | ime-3: Korean typed on the two-set layout (K234) | K234 |
| ime-4 | ime-4: Japanese kana typed in romaji (K234) | K234 |
| ime-5 | ime-5: several input methods in one ime, switched by F8 (K234) | K234 |
| ime-6 | ime-6: kanji for the Japanese method - a small dictionary, offered as numbered candidates (K234) | K234 |
| index-tree-1 | Indexes as B+trees: TaajFS version 12 (index-tree-1) | J112, J113 |
| inline-1 | Small files in their inodes - TaajFS version 19 (inline-1) | J115 |
| k14-power-route-12 | power's Route made 12 (k14-power-route-12, K14) | K14 |
| k14-prt-1 | PCI interrupt routing from `_PRT`, step 1: worked out by power, applied by the kernel (K14) | K14, K75 |
| k14-prt-2 | PCI interrupt routing from `_PRT`, step 2: init asks power, tells the kernel (K14) | K14, K147 |
| k14-prt-3 | Wired pins behind PCI bridges, and the disk drivers on their pins (k14-prt-3, K14) | K14 |
| k14-route-first | power's route answers read before its kinds (k14-route-first, K14) | K14, K15 |
| k22-a64-tx-1 | AArch64's log by the PL011's transmit interrupt (k22-a64-tx-1, K22) | K22 |
| k228-step0-note | K228 step 0 can start: the tap device is ready on TheJat-WSL (a note in the work list) | K228, K210 |
| k79-a64-its-1 | The ITS's LPIs spread over the CPUs (k79-a64-its-1, K79-its) | K79 |
| k79-a64-spread-1 | AArch64's message interrupts spread over the CPUs (k79-a64-spread-1) | K79 |
| k79-nic-msix-1 | The network cards' rings on MSI-X vectors of their own (k79-nic-msix-1) | K79 |
| k82-hunt-1 | A race hunt over the kill points (k82-hunt-1, K82) | K82 |
| k82-kill-2 | Drivers killed at random points, and two at once (k82-kill-2, K82) | K82 |
| keyd-hibernate-1 | keyd: the hibernation image's key on a channel of its own (keyd-hibernate-1: K245) | K245 |
| layouts-1 | layouts-1: UK, Spanish and Italian keyboards (K234) | K234 |
| lid-1 | The lid switch (lid-1: K17's rest) | K17, K18 |
| lid-setting-1 | The lid's action as a setting that lasts (lid-setting-1: K159's leftover) | K159, K150 |
| lineedit-words | One rule for words, in edit and at the shell's prompt (lineedit-words) | - |
| live-1 | Live queries: a query that stays open (live-1) | J112, J113, J69 |
| lldb-1 | LLDB debugs TheTaaJ programs (lldb-1) | - |
| locks-1 | Advisory file locks (locks-1) | K261 |
| locks-2 | Locks: hard links, and EINTR (locks-2) | J109 |
| longnames-stores-1 | Long names on other systems' volumes (longnames-stores-1) | J118, J119 |
| mnt-usb-1 | USB sticks at /mnt as they come and go (mnt-usb-1) | K78, J67 |
| names-tree-1 | The names map by directory: TaajFS version 13 (names-tree-1) | - |
| names255-1 | Names of 255 bytes, a free map of two levels, and resizing (names255-1) | J118 |
| names255-2 | Names of 255 bytes for programs: the file protocol's version 2 (names255-2) | J118 |
| net-rings-1 | A stream's bytes through shared rings (net-rings-1) | K210, K228 |
| net-usb-1 | A USB network adapter that comes and goes (net-usb-1) | - |
| nic-pin-1 | The modern virtio network card on its pin (nic-pin-1, K14 step 7) | K14 |
| night-b10 | The night's batch 10, built (night-b10) | - |
| night-b11 | The night's batch 11, built (night-b11) | - |
| night-b12 | The night's batch 12, built (night-b12) | K232 |
| night-b13 | The night's batch 13, built (night-b13) | - |
| night-b14 | The night's batch 14, built (night-b14) | - |
| night-b15 | The night's batch 15, built (night-b15) | - |
| night-b16 | The night's batch 16, built (night-b16) | K14 |
| night-b17 | The night's batch 17, built (night-b17) | - |
| night-b18 | The night's batch 18, built (night-b18) | - |
| night-b19 | The night's batch 19, built (night-b19) | - |
| night-b4 | The night's batch 4, built (night-b4) | - |
| night-b5 | The night's batch 5, built (night-b5) | - |
| night-b6 | The night's batch 6, built (night-b6) | - |
| night-b7 | The night's batch 7, built (night-b7) | - |
| night-b8 | The night's batch 8, built (night-b8) | - |
| night-b9 | The night's batch 9, built (night-b9) | K279, K127 |
| ntfs-1 | NTFS, read only (ntfs-1) | J119 |
| ntfs-2 | NTFS written: files changed, grown, cut, made and removed (ntfs-2) | - |
| ntfs-3 | NTFS directories as B+ trees: splits, merges, directories, renames (ntfs-3) | - |
| ntfs-4 | NTFS names one at a time, trees that shrink, big directories (ntfs-4) | - |
| nvme-apst-1 | NVMe disks go to their idle power states by themselves (nvme-apst-1: K83's first device, APST) | K83 |
| own-index-1 | A file's own name, size and time indexed: TaajFS version 14 (own-index-1) | - |
| p256-ecdh-1 | ECDH on P-256 (p256-ecdh-1) | - |
| p256-points-1 | P-256 points in SEC 1's formats, and key pairs (p256-points-1) | - |
| paint-1 | paint-1: a drawing program (K236) | K236, K279 |
| perf-loop-1 | Each CPU's speed chosen from its load (perf-loop-1, K157's P-states, step 2: the scheduler's half) | K157 |
| pkgfs-hash | Every file in /system says its signed SHA-256 (pkgfs-hash, K216 with J99) | K216, J99, J111 |
| power-1 | The screen off when idle; the CPU's temperature (power-1: K244, K243) | K244, K243 |
| power-2 | Power profiles and measuring power (power-2: K246, K247) | K246, K247 |
| power-3 | Hibernation's first step: an image of memory written, sealed and checked on the next boot (power-3: K245) | K245 |
| power-4 | Hibernation resumes (power-4: K245's second half) | K245 |
| power-5 | After a resume, the drivers start again (power-5: K245) | K245 |
| power-events-1 | Power events for any program that asks (power-events-1: K159) | K159, K15 |
| power-setting-2 | The power button's action as a setting, and settingsd watched again after a restart (power-setting-2) | K159 |
| power-usb-1 | USB selective suspend, power's side: the policy sent to the bus (power-usb-1: K83) | K83 |
| pss-1 | The processors' P-states read and said (pss-1: K157's P-states, first step) | K157 |
| pss-2 | P-states handed to the kernel: PERF_STATES, its checks, and power's side (pss-2: K157) | K157 |
| python-1 | Python on TheTaaJ: CPython 3.14.4, built in one program | K264, K260 |
| query-1 | Indexes and queries: files found by their attributes, TaajFS version 11 (query-1) | J112, J111, J113 |
| query-c-1 | Queries from C: fs_query.h, fs_index.h and fs_attr.h (query-c-1) | J113, J111, J112 |
| reader-queue-1 | reader-queue-1: the display's own words first (K127) | K127 |
| reader-queue-term-1 | The terminal says a window's own text after the display's (reader-queue-term-1) | K127 |
| rtl8168-1 | Realtek RTL8111/8168: the crate (rtl8168-1: K6) - step 1 of 2 | K6 |
| sched-10 | Where CPUs sit: AArch64's cores, NUMA nodes from the SRAT, hybrid CPUs seen; the SMP self-test's patience (sched-10, K255/K256's n | K255, K256, K258 |
| sched-11 | A call's switches taken apart: the scheduler entered, the next thread chosen, its address space loaded; 2 KiB less written per cho | K254, K251 |
| sched-12 | A wait that need not wait answers at once, inside the scheduler's own wait (sched-12, K254 with TheJat-WSL's portwait-1) | K254 |
| sched-13 | An idle CPU never halts claimed (sched-13, K?-cpu2-idle) | - |
| sched-14 | K252's loaded wake: the x2APIC when asked for, to compare at night (sched-14) | K252, K7 |
| sched-24 | CPUs taken offline and back while running (sched-24, K256's third part) | K256 |
| sched-25 | An offline CPU switched off by the firmware, and started again (sched-25, K256's rest on AArch64) | K256 |
| sched-26 | CPUs offline and back for programs: CPU_STATE (90) behind the power right, and `cpus` (sched-26, K256) | K256 |
| sched-8 | POSIX's real-time calls, and where a loaded wake-up's time goes (sched-8, K253, K252) | K253, K252, K99 |
| sched-9 | Where a thread switch's time goes (K254), and hyper-threads seen by the scheduler (K256's first step) | K254, K256, K255, K94, K71 |
| scrub-steps-1 | The scrub's walk in steps (scrub-steps-1) | - |
| sdhci-k80-1 | The SD card's ADMA2 at the client's memory (sdhci-k80-1) | K220, K27, K80 |
| search-1 | search-1: files and settings found by name (K233's search launcher, its second part) | K233 |
| security-1 | A packet for an outside security review (security-1: K250, MaK-WSL's part) | K250, K248, K249 |
| settings-layouts-1 | settings-layouts-1: every keyboard layout in the settings window (K234) | K234, K121, K127 |
| sh1-keys-1 | SH1_KEYS without mailbox 83's workaround (sh1-keys-1) | - |
| shell-10 | The highlighting reads quotes (shell-10) | K268 |
| shell-11 | Tab inside quotes, and names put in inert (shell-11) | - |
| shell-12 | Syntax errors marked as the line is typed (shell-12) | K268 |
| shell-13 | Installed packages, subcommands' notes, and /bin watched (shell-13) | K267, K268, J69 |
| shell-14 | Why a line is wrong, shown before Enter (shell-14) | K268 |
| shell-15 | The root watched too, for programs put there (shell-15) | K268 |
| shell-16 | A new tab or pane starts where its shell was (shell-16) | - |
| shell-17 | The `history` command (shell-17) | J83 |
| shell-4 | Jobs in scripts, as at the keyboard (shell-4b, J84) | J84, J82 |
| shell-5 | A prompt of one's own, and a shell in colour (shell-5) | K266, K268, K269 |
| shell-6 | Completion beyond names, and sh-1's language at the keyboard (shell-6) | K267, J120, J123 |
| shell-7 | `trap` at the keyboard on the kernel's signals (shell-7) | J120 |
| shell-8 | `$VARIABLES` in PS1 (shell-8) | K266 |
| shell-9 | Tab says what options do; subcommands have their own arguments (shell-9) | K267 |
| shell-bytes-1 | The shell at the keyboard writes and captures bytes (shell-bytes-1) | - |
| shell-glob-1 | The shell's wildcards and cd reach into /mnt (shell-glob-1) | - |
| shlib-1 | Shared libraries and prepared images: the design, and imaged's protocol (shlib-1, K216, J90) | K216, J90, K212, J58 |
| shlib-10 | dlsym(RTLD_NEXT): the next definition after the caller's object (shlib-10, K216) | K216 |
| shlib-11 | libc.so exports its own memcpy, memmove, memset, memcmp, bcmp and strlen (shlib-11) | - |
| shlib-2 | Linking ahead of time: imaged links a program with its libraries from /system/lib into one static image; every program says its fl | K216 |
| shlib-3 | Thread-locals in several objects linked into one block, and TLS descriptors (shlib-3, K216 step 4) | K216, K212 |
| shlib-4 | Every library's constructors and destructors run, in the image's order (shlib-4, K216 step 2) | K216, K212 |
| shlib-5 | RELRO: a library's GOT and constant pointers read-only once relocated (shlib-5, K216 step 2) | K216 |
| shlib-6 | dl_iterate_phdr once per object: an unwinder finds a library's code (shlib-6, K216 step 4) | K216 |
| shlib-7 | dlsym, dladdr, and dlopen of what the image holds (shlib-7, K216 step 5's first half) | K216, K212 |
| shlib-8 | Loading a library later: dlopen over imaged's Load and the kernel's map (shlib-8, K216 step 5's second half) | K216 |
| shlib-9 | Thread-locals in a library loaded later: a static reserve in every thread (shlib-9, K216) | K216 |
| smallfiles-1 | Small files measured beside Linux's ext4, and TaajFS's block check made four times faster (smallfiles-1) | J115, J116, J118 |
| smallfiles-2 | Where a file request's time goes in the file service, and a lookup six times faster (smallfiles-2) | J115 |
| smallfiles-3 | A file made by OPEN, answered before its commit - built, measured, and left off (smallfiles-3) | J115 |
| smallfiles-4 | The deferred create's slowdown, bisected to its one commit - and left off (smallfiles-4) | J115 |
| snap-1 | Snapshots of a TaajFS volume (snap-1) | J114, J102 |
| sound-2 | Volume and mute; FLAC files played (sound-2: K237, K238's first part) | K237, K238, K47 |
| sound-3 | Less delay for sound: the card's interrupt paces it (sound-3: K239) | K239 |
| sound-4 | The mixer at 48 kHz, a windowed-sinc resampler, 24-bit and multichannel sound, and the codec quirk table (sound-4: K242, K241) | K242, K241 |
| sound-5 | WAV files of every common encoding: 8-bit, float, A-law and mu-law (sound-5: K48's rest) | K48 |
| sound-6 | Dither when the mixer cuts 24 bits to 16 (sound-6) | - |
| sound-7 | Recording at 24 bits (sound-7) | K242 |
| sound-8 | The WAV reader fuzzed (sound-8) | K189 |
| spawn-2 | Inside a program's start: libc's and init's steps timed (spawn-2, K212 step 2's first part) | K212 |
| spawn-3 | libc asks imaged for programs linked against shared libraries (spawn-3, K216's first code) | K216, J90 |
| spawn-4 | A program's .bss is charged at load but filled when first touched, not zeroed at every start; a start's page plan in one place, te | K212, J29, K87 |
| spawn-5 | libc.so's pages shared between different programs: an image composed of several sealed objects (spawn-5, K212) | K212 |
| spawn-6 | Frames zeroed ahead by idle CPUs (spawn-6, K212 step 4's rest) | K212, K69, K92 |
| stop-1 | Init stops with SIGTERM before SIGKILL; a closed terminal is a hang-up (stop-1) | - |
| stop-2 | At the session's end, SIGTERM reaches what the shell started (stop-2) | - |
| suspend-1 | Suspend to RAM: ACPI S3 (suspend-1: K18) | K18 |
| suspend-2 | Suspend with every CPU: the others parked and started again (suspend-2: K18) | K18 |
| suspend-3 | Programs waited for before a suspend, with a time limit (suspend-3: K158's other half) | K158, K159 |
| sysinfo-power | sysinfo shows power (sysinfo-power: K246, K247 with K227) | K246, K247, K227 |
| term-1 | The terminal speaks xterm: control codes, colours, the history (term-1) | K269, K270 |
| term-10 | Every match of the search highlighted (term-10) | K274 |
| term-11 | A split's halves resized, by keys and by dragging (term-11) | K271 |
| term-12 | The keypad's Enter and slash in the application's form (term-12) | - |
| term-13 | The terminal's zoom kept for the next start (term-13) | K150, K272 |
| term-14 | The terminal's own bold and italic faces (term-14) | K272, K117, K269 |
| term-15 | The terminal's tabs and panes kept for the next start (term-15) | - |
| term-16 | Bracketed paste at the shell's prompt (term-16) | - |
| term-17 | Titles and the clipboard from programs: OSC 0, 2 and 52 (term-17) | - |
| term-18-private | term-18's boot check sees a directory as private (term-18-private) | - |
| term-18 | The kept layout keeps each pane's directory (term-18) | - |
| term-19 | The text wrapped again when the terminal's width changes (term-19) | K45, J57 |
| term-2 | The terminal zooms, finds and follows links (term-2) | K272, K274, K270, K43 |
| term-20 | A kept layout's first pane starts in its directory too (term-20) | - |
| term-21 | The main screen wrapped again after a full-screen program (term-21) | J48 |
| term-22 | Programs may ask the terminal's colours (term-22) | - |
| term-23 | A program may say where it is (term-23, OSC 7) | - |
| term-24 | Links a program writes (term-24, OSC 8) | - |
| term-3 | The terminal's tabs, panes and mouse (term-3) | K271, K273 |
| term-4 | The terminal follows the theme, keeps every pane through a crash, and splits again (term-4) | K231, K271 |
| term-5 | `exit` closes a pane whose shell opened other panes (term-5) | - |
| term-6 | The terminal answers reports, and has the application modes (term-6) | K269, K273 |
| term-7 | 24-bit colour, exact (term-7) | K269 |
| term-8 | Hover moves for 1003, and links under the pointer (term-8) | K274 |
| term-9 | The keys move between panes by the keyboard (term-9) | K271 |
| theme-1 | The theme in the settings window (theme-1, K231) | K231 |
| thermal-1 | The firmware's thermal zones (thermal-1: K243) | K243, K157 |
| tls-2 | TLS with the public web's certificates: RSA and ECDSA (tls-2) | K37, K235 |
| tls-3 | TLS servers with ECDSA P-256 keys (tls-3) | - |
| touch-1 | touch-1: a touchscreen's gestures (K232) | K232 |
| touch-2 | touch-2: hid sends a virtio touchscreen's fingers to the display, and the touchscreen boot test (K232) | K232 |
| trim-1 | TRIM, quotas per owner, and compressed files (trim-1) | J117 |
| trim-2 | TRIM on TheTaaJ's own disks (trim-2) | J117 |
| tsc-1 | The clock's rate: stated where the platform states it, measured well where it does not (tsc-1) | - |
| tsc-2 | The clock's rate: kvmclock's scale under KVM, refined against the CMOS clock elsewhere (tsc-2) | - |
| tsc-3 | The PIT's windows that a stopped vCPU spoilt, seen and set aside (tsc-3) | - |
| usb-disk-1 | usb-disk-1: sticks besides the system disk, served as disks of their own (K78's rest) | K78 |
| usb-disk-2 | usb-disk-2: the system's stick by what is written on it - the boot disk's identity in BootInfo (K78, part 4) | K78 |
| usb-hid-report-1 | usb-hid-report-1: USB HID devices beyond the boot protocol - tablets, touchscreens, report-protocol mice (K78's classes) | K78 |
| usb-iso-1 | A USB speaker: isochronous transfers, and its class driver feeding the audio service (usb-iso-1: K240) | K240 |
| usb-numbers-1 | usb-iso-1's numbers made unique: ISO 17, SPEAKER 9 (usb-numbers-1) | K240 |
| usb-numbers-2 | watchdog-1's USB message made unique: DUMP 18 (usb-numbers-2) | - |
| usb-pin-1 | usb-pin-1: the xHCI on its pin when it has no MSI (K14) | K14, K75 |
| usb-suspend-1 | USB selective suspend, step 1: the bus suspends root ports whose device nobody drives, when power's policy allows (usb-suspend-1:  | K83, U0, U3 |
| usb-touch-1 | usb-touch-1: USB touchscreens, their fingers to the display as Touch frames (K232) | K232, K78 |
| usb-volid-1 | usb-volid-1: the system's stick known by its TaajFS volume id (K78) | K78 |
| usbnet-1 | usbnet-1: USB network adapters (CDC-ECM), served as a network card | - |
| usbnet-2 | usbnet-2: phone tethering over USB - CDC-NCM, its blocks checked whole | - |
| usbnet-3 | usbnet-3: RNDIS, the last choice, on an allow-list | - |
| usbnet-fix-1 | Two blockers for TheJat-WSL's net-usb-1 and the usb batch (usbnet-fix-1) | - |
| usbserial-1 | usbserial-1: USB serial adapters, a class driver of their own (K78's classes) | K78, K3 |
| video-1 | video-1: films in a window (K236) | K236 |
| virtio-used-1 | virtio queues: what the device gives back, checked (virtio-used-1) | - |
| voice-1 | The voice's settings: rate, pitch and volume (voice-1) | K127, K150 |
| volid-1 | A TaajFS volume id - version 20 (volid-1) | - |
| vsound-1 | Sound through virtio-snd: AArch64's voice (vsound-1) | K127, K47 |
| vsound-2 | vsound acts on what its queues found (vsound-2) | - |
| vtd-ir-2 | VT-d interrupt remapping, per unit: a device raises only its own interrupts (K27) | K27 |
| waitpid-events-2 | WNOHANG tells stops and continues too (waitpid-events-2, K45) | K45 |
| watch-sweep-1 | A closed watch let go when it is closed (watch-sweep-1) | K146 |
| watchdog-1 | The watchdog: a hung kernel found, recorded and reset (watchdog-1: K223, K222's rest) | K223, K222, K72 |
| wifi-1 | Wi-Fi above the card: frames, WPA2's handshake and CCMP (wifi-1) | K218 |
| wifi-2 | WPA3's SAE: commit and confirm on P-256 (wifi-2) | K218 |
| wifi-card-1 | The first Wi-Fi card's driver: which chip, its firmware, and how its frames reach `wifi` (wifi-card-1: K218's driver half, design  | K218 |
| write-whole-1 | A file's whole contents in one request (write-whole-1) | - |

## Rows of `docs/items/` that say done there and not on main

Few: most finished items were never marked in their row.

| List | Item | What | Branch named last |
|---|---|---|---|
| era-13.md | K228 | The network faster than Linux (the user, 2026-12-09: one item, for later; written by MaK-W | - |
| era-14.md | J112 | Indexes and queries: an attribute (and name, size, time) indexed on a volume, and a QUERY  | - |
| era-14.md | J113 | Live queries: a query that stays open and sends a message when a file starts or stops matc | - |
| era-14.md | J119 | Other systems' disks (the user, 2026-12-09: for later; written by MaK-WSL/sched at the use | - |
| era-20.md | J84 | & and job control in scripts as at the keyboard | shell-4b |
| mak-wsl.md | K210 | A stream's bytes through shared rings between the network service and a program (K54's oth | - |
