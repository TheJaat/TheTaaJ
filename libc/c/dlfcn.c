/* dlfcn.c - dlsym's front (shlib-10): it hands the Rust half
 * (libc/src/dynamic.rs, __taaj_dlsym) its caller's address, which only
 * the compiler knows here. RTLD_NEXT needs it: the search starts after
 * the object that holds the caller, as a wrapper of malloc or open
 * finds the definition it wraps. */

#include <dlfcn.h>

void *__taaj_dlsym(void *handle, const char *name, const void *caller);

void *dlsym(void *handle, const char *name)
{
    return __taaj_dlsym(handle, name, __builtin_return_address(0));
}
