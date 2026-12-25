/* jitdeny.c - jitcheck without the jit handle (jit-1): the same program,
 * with no manifest, so it is given no names - "jit" not among them. Every
 * PROT_EXEC is refused, and the code it wrote never runs. */

#define JITCHECK_WITHOUT 1
#include "jitcheck.c"
