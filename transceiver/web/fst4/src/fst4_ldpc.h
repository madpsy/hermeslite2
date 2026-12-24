// FST4's forward error correction: WSJT-X's (240,101) LDPC code with its 24-bit CRC (lib/fst4 at 567ad29ce:
// decode240_101.f90, osd240_101.f90, encode240_101.f90, ldpc_240_101_*.f90), the counterpart of FST4W's in
// fst4w_ldpc.h, whose get_crc24 it uses. The same results as the reference from the same soft bits, to the bit: the
// message, codeword, hard errors, dmin and decoder type, and the same message101 and cw left behind when decoding fails
// (fst4_decode unpacks those too, and its hash tables learn from them).
//
// What it rests on is what fst4w_ldpc.h does: no fused multiply-adds, float sums in the Fortran's order, tanhf,
// lib/indexx.f90's sort.
//
// decode240_101.f90, osd240_101.f90, encode240_101.f90: Steven Franke, K9AN, and Joe Taylor, K1JT, WSJT-X (GNU GPL v3),
// and so is this.
#pragma once

#include <array>
#include <cstdint>
#include <vector>

namespace fst4 {

// encode240_101(message, codeword): 101 message bits (77 + CRC24) to 240.
void encode240_101(const int8_t message[101], int8_t codeword[240]);

class Ldpc {
public:
    // decode240_101(llr, Keff=91, maxosd=2, norder=3, apmask, message101, cw, ntype, nharderror, dmin), the values
    // fst4_decode calls it with. dmin is left alone when decoding fails, as there.
    void decode240_101(const float llr[240], const int8_t apmask[240], int8_t message101[101], int8_t cw[240],
                       int& ntype, int& nharderror, float& dmin);

    // osd240_101(llr, k=91, apmask, ndeep=3, message101, cw, nhardmin, dmin), on 240-bit words.
    void osd240_101(const float llr[240], const int8_t apmask[240], int8_t message101[101], int8_t cw[240],
                    int& nhardmin, float& dmin);

    // 240 bits as four words: position p (from 1, as the Fortran's) is bit p-1.
    using Bits = std::array<uint64_t, 4>;

private:
    std::vector<Bits> gen_;  // osd240_101's SAVEd generator, a row a message bit (made on the first call)
    std::vector<int> first_, last_, next_, i1_, i2_;  // boxit101's tables (common /boxes/)
};

}  // namespace fst4
