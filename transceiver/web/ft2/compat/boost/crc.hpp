// boost::augmented_crc as lib/crc14.cpp uses it, so that Boost isn't needed: the remainder of the data, whose last
// Bits bits hold the CRC (or zeros), divided by the polynomial, most significant bit first.
#ifndef FT2_BOOST_CRC_HPP
#define FT2_BOOST_CRC_HPP

#include <cstddef>

namespace boost
{
template <std::size_t Bits, unsigned long Poly>
unsigned long augmented_crc (void const* data, std::size_t n)
{
  unsigned char const* const d = static_cast<unsigned char const*> (data);
  unsigned long r = 0;
  for (std::size_t i = 0; i < 8 * n; ++i)
    {
      bool const out = (r >> (Bits - 1)) & 1;
      r = ((r << 1) | ((d[i / 8] >> (7 - i % 8)) & 1)) & ((1ul << Bits) - 1);
      if (out) r ^= Poly;
    }
  return r;
}
}

#endif
