// HL2TRX: std::transform_reduce as GNU's C++ library sums it, four products at a time and the four in pairs (the
// standard leaves the order open, and Emscripten's library goes one by one: other last bits). GCC's <numeric>, GPL v3
// with the GCC Runtime Library Exception.
#pragma once

namespace hl2trx {

template <typename It1, typename It2, typename T, typename Sum, typename Product>
T transform_reduce(It1 a, It1 const end, It2 b, T sum, Sum add, Product of) {
    while (end - a >= 4) {
        T const v1 = add(of(a[0], b[0]), of(a[1], b[1]));
        T const v2 = add(of(a[2], b[2]), of(a[3], b[3]));
        sum = add(sum, add(v1, v2));
        a += 4;
        b += 4;
    }
    for (; a != end; ++a, (void)++b) sum = add(sum, of(*a, *b));
    return sum;
}

}  // namespace hl2trx
