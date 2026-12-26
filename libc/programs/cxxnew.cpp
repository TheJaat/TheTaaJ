// cxxnew.cpp - a program with its own operator new and delete (K216
// step 7, k216-shared-7).
//
// C++ lets a program replace the global operator new and delete; every
// allocation then comes to the program's own, including those made by
// the standard library's code. Linked with libc++.a that is the static
// linker's doing. Linked with libc++.so, the allocations made inside
// libc++.so (std::string's append, std::stringbuf's growth: compiled
// into the library, not into this program) reach this program's
// operator new only if imaged binds libc++.so's references to the
// program's definitions first, as every ELF dynamic linker does - which
// is why libc++.so is not linked -Bsymbolic (tools/build-cxx.sh).
//
// Prints "c++ new: the library's allocations reach the program's
// operator new (...)" and exits 0; or says what failed and exits 1.
// "cxxnew hold SECONDS" then waits that long before it ends: a C++
// program that is there to be measured (cxx-test.sh's `ps`, static
// against shared).

#include <cstdio>
#include <cstdlib>
#include <new>
#include <sstream>
#include <string>
#include <unistd.h>

static unsigned long allocations;
static unsigned long frees;

void *operator new(std::size_t size)
{
    allocations++;
    void *p = std::malloc(size ? size : 1);
    if (!p)
        throw std::bad_alloc();
    return p;
}

void operator delete(void *p) noexcept
{
    if (p)
        frees++;
    std::free(p);
}

void operator delete(void *p, std::size_t) noexcept
{
    ::operator delete(p);
}

int main(int argc, char **argv)
{
    unsigned long made;
    {
        // append(size_type, value_type) is an extern template of
        // libc++'s: its code, and so its call to operator new, is in the
        // library. A length the compiler cannot see, past the short form.
        std::string text;
        unsigned long before = allocations;
        text.append(static_cast<std::size_t>(200 + argc), 'x');
        made = allocations - before;
        // And stringbuf's growth, another extern template.
        std::ostringstream out;
        for (int i = 0; i < 100; i++)
            out << text << i;
        if (out.str().size() < 100 * 200) {
            std::printf("cxxnew: FAILED: the stream holds %zu bytes\n", out.str().size());
            return 1;
        }
    }
    if (made == 0) {
        std::printf("cxxnew: FAILED: the library's allocation did not reach the program's operator new\n");
        return 1;
    }
    if (frees == 0) {
        std::printf("cxxnew: FAILED: nothing was freed through the program's operator delete\n");
        return 1;
    }
    std::printf("c++ new: the library's allocations reach the program's operator new (%lu in all, %lu frees)\n", allocations, frees);
    std::fflush(stdout);
    if (argc == 3 && std::string(argv[1]) == "hold")
        sleep(static_cast<unsigned>(std::atoi(argv[2])));
    return 0;
}
