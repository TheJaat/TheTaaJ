/* python_hacl_namespaces.h - TheTaaJ's, in place of CPython's (k180-2).
 *
 * HACL*'s headers include this file by name to rename HACL*'s functions.
 * CPython's (not copied into ports/hacl-blake2s) names them
 * _Py_LibHacl_*; Python on TheTaaJ links its own HACL* under those
 * names, and libc carries crypto's audited library, so ours are
 * taaj_hacl_*: the two never define the same name. Only the functions
 * ports/hacl-blake2s defines. */

#ifndef _PYTHON_HACL_NAMESPACES_H
#define _PYTHON_HACL_NAMESPACES_H

#define Lib_Memzero0_memzero0 taaj_hacl_Lib_Memzero0_memzero0
#define Hacl_Hash_Blake2s_copy taaj_hacl_Hacl_Hash_Blake2s_copy
#define Hacl_Hash_Blake2s_digest taaj_hacl_Hacl_Hash_Blake2s_digest
#define Hacl_Hash_Blake2s_finish taaj_hacl_Hacl_Hash_Blake2s_finish
#define Hacl_Hash_Blake2s_free taaj_hacl_Hacl_Hash_Blake2s_free
#define Hacl_Hash_Blake2s_hash_with_key taaj_hacl_Hacl_Hash_Blake2s_hash_with_key
#define Hacl_Hash_Blake2s_hash_with_key_and_params taaj_hacl_Hacl_Hash_Blake2s_hash_with_key_and_params
#define Hacl_Hash_Blake2s_info taaj_hacl_Hacl_Hash_Blake2s_info
#define Hacl_Hash_Blake2s_init taaj_hacl_Hacl_Hash_Blake2s_init
#define Hacl_Hash_Blake2s_malloc taaj_hacl_Hacl_Hash_Blake2s_malloc
#define Hacl_Hash_Blake2s_malloc_with_key taaj_hacl_Hacl_Hash_Blake2s_malloc_with_key
#define Hacl_Hash_Blake2s_malloc_with_params_and_key taaj_hacl_Hacl_Hash_Blake2s_malloc_with_params_and_key
#define Hacl_Hash_Blake2s_reset taaj_hacl_Hacl_Hash_Blake2s_reset
#define Hacl_Hash_Blake2s_reset_with_key taaj_hacl_Hacl_Hash_Blake2s_reset_with_key
#define Hacl_Hash_Blake2s_reset_with_key_and_params taaj_hacl_Hacl_Hash_Blake2s_reset_with_key_and_params
#define Hacl_Hash_Blake2s_update taaj_hacl_Hacl_Hash_Blake2s_update
#define Hacl_Hash_Blake2s_update_last taaj_hacl_Hacl_Hash_Blake2s_update_last
#define Hacl_Hash_Blake2s_update_multi taaj_hacl_Hacl_Hash_Blake2s_update_multi

#endif
