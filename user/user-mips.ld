/* user-mips.ld - MIPS's addition to user.ld (K173, k173-1), given to
 * the link before it: lld 21 takes an INSERT only from a script read
 * before the one holding the section it names (measured: after it, the
 * INSERT is ignored with no message).
 *
 * MIPS code reaches its GOT through gp, with 16-bit offsets
 * (R_MIPS_GOT_PAGE, R_MIPS_GOT_DISP, ...), and the linker puts gp 0x7ff0
 * past the start of the output section holding .got. user.ld puts .got
 * at the end of .data, so in a program whose .data is bigger than 32 KiB
 * (threadcheck's is 234 KiB) the GOT is out of reach and the link fails.
 * Here the GOT is its own output section, first in the data segment:
 * gp is then the GOT's, whatever .data's size. user.ld itself is left
 * as it is, so the other CPUs' programs do not change. */
SECTIONS
{
    .got : { *(.got .got.*) } :data
}
INSERT BEFORE .data;
