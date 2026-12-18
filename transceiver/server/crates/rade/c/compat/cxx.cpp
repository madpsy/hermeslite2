// hl2trx's: what the callsign coding (rade_text.cpp, C++) would otherwise take from the C++ library, so none is linked
// and the server carries no C++ runtime on any platform.
//
// - operator new and delete, for its one object (rade_text_create), on malloc and free. With no exceptions there's
//   nothing to throw: running out of memory aborts, as Rust's allocator does. (They're the program's operator new and
//   delete: the server links no other C++. Should something bring a C++ library in, these replace its own, which is
//   allowed, and behave the same but for aborting where it would throw.)
// - std::__throw_length_error, which libstdc++'s containers call (V2's callsign coding, growing a vector past its
//   max_size(), which it never does): it aborts, there being nothing to throw. Only with libstdc++ (GNU/Linux,
//   MinGW): libc++ (macOS) doesn't call it.
// - ldpc_decode(), which only reading a callsign uses (rade_text_rx): the server sends callsigns and never reads them
//   (receiving is the page's), so ldpc_decode.cpp, which needs the C++ library, isn't built and this stands in for it.
#include <cstdlib>
#include <new>

#include "ldpc_decode.h"

void *operator new(std::size_t n)
{
    void *p = std::malloc(n ? n : 1);
    if (p == nullptr)
        std::abort();
    return p;
}
void operator delete(void *p) noexcept { std::free(p); }
void operator delete(void *p, std::size_t) noexcept { std::free(p); }

#if defined(__GLIBCXX__)
namespace std
{
[[noreturn]] void __throw_length_error(const char *) { std::abort(); }
}
#endif

LDPCDecodeResult ldpc_decode(const RADE_COMP *, const float *, float, int)
{
    std::abort();
}
