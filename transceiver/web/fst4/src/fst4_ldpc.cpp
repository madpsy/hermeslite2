// FST4's (240,101) LDPC decoding (fst4_ldpc.h): WSJT-X's lib/fst4 decode240_101.f90, osd240_101.f90 (with
// mrbencode101, nextpat101, boxit101, fetchit101) and encode240_101.f90 at 567ad29ce, step for step; decode240_101 as
// fst4w_ldpc.cpp has decode240_74. osd240_101 works on bit sets where the Fortran has arrays of bytes: the same
// patterns in the same order, the same float sums in the same order.
//
// Steven Franke, K9AN, and Joe Taylor, K1JT, WSJT-X (GNU GPL v3), and so is this.
#include "fst4_ldpc.h"

#include <cmath>
#include <cstring>

#include "fst4w_ldpc.h"  // get_crc24
#include "wsprd_osd.h"   // indexx

namespace fst4 {

namespace {

#include "fst4_ldpc_tables.inc"

constexpr int N = 240, K = 101, M = N - K;
constexpr int KEFF = 91;  // osd240_101's k: the 77 message bits and the CRC bits left to check it by

using Bits = Ldpc::Bits;

bool get(const Bits& b, int p) { return (b[(p - 1) >> 6] >> ((p - 1) & 63)) & 1; }
void flip(Bits& b, int p) { b[(p - 1) >> 6] ^= uint64_t(1) << ((p - 1) & 63); }
void put(Bits& b, int p, bool v) {
    if (get(b, p) != v) flip(b, p);
}
Bits operator^(const Bits& a, const Bits& b) { return {a[0] ^ b[0], a[1] ^ b[1], a[2] ^ b[2], a[3] ^ b[3]}; }
int count(const Bits& b) {
    return __builtin_popcountll(b[0]) + __builtin_popcountll(b[1]) + __builtin_popcountll(b[2]) + __builtin_popcountll(b[3]);
}
// Bits p..p+n-1, the first the lowest.
uint64_t bits_at(const Bits& b, int p, int n) {
    const int i = (p - 1) >> 6, s = (p - 1) & 63;
    uint64_t v = b[i] >> s;
    if (s && i < 3) v |= b[i + 1] << (64 - s);
    return v & ((uint64_t(1) << n) - 1);
}

// encode240_101's generator matrix, from the hex rows.
struct Generator {
    int8_t gen[M][K];
    Generator() {
        std::memset(gen, 0, sizeof gen);
        for (int i = 0; i < M; ++i) {
            for (int j = 1; j <= 26; ++j) {
                const char c = kGen[i][j - 1];
                const int istr = c <= '9' ? c - '0' : c - 'a' + 10;
                const int ibmax = j == 26 ? 1 : 4;
                for (int jj = 1; jj <= ibmax; ++jj) {
                    const int icol = (j - 1) * 4 + jj;
                    if ((istr >> (4 - jj)) & 1) gen[i][icol - 1] = 1;
                }
            }
        }
    }
};

// platanh(x, y): a piecewise-linear atanh (lib/platanh.f90).
float platanh(float x) {
    int isign = +1;
    float z = x;
    if (x < 0) {
        isign = -1;
        z = std::fabs(x);
    }
    if (z <= 0.664f) return x / 0.83f;
    if (z <= 0.9217f) return static_cast<float>(isign) * (z - 0.4064f) / 0.322f;
    if (z <= 0.9951f) return static_cast<float>(isign) * (z - 0.8378f) / 0.0524f;
    if (z <= 0.9998f) return static_cast<float>(isign) * (z - 0.9914f) / 0.0012f;
    return static_cast<float>(isign) * 7.0f;
}

// nxor = ieor(hdec, cw), hdec the hard decisions on llr: nharderror = sum(nxor), dmin = sum(nxor*abs(llr)).
void hard_errors(const float* llr, const int8_t* cw, int& nharderror, float& dmin) {
    int nh = 0;
    float d = 0.0f;
    for (int i = 0; i < N; ++i) {
        const int nxor = (llr[i] >= 0 ? 1 : 0) ^ cw[i];
        nh += nxor;
        d += static_cast<float>(nxor) * std::fabs(llr[i]);
    }
    nharderror = static_cast<int8_t>(nh);  // the sum of an integer*1 array: wraps past 127
    dmin = d;
}

}  // namespace

void encode240_101(const int8_t message[101], int8_t codeword[240]) {
    static const Generator g;
    int8_t pchecks[M];
    for (int i = 0; i < M; ++i) {
        int nsum = 0;
        for (int j = 0; j < K; ++j) nsum += message[j] * g.gen[i][j];
        pchecks[i] = static_cast<int8_t>(nsum % 2);
    }
    std::memcpy(codeword, message, K);
    std::memcpy(codeword + K, pchecks, M);
}

void Ldpc::decode240_101(const float llr[240], const int8_t apmask[240], int8_t message101[101], int8_t cw[240],
                         int& ntype, int& nharderror, float& dmin) {
    const int maxiterations = 30, maxosd = 2;
    float zsave[maxosd][N];  // zsave(N,3)
    float toc[M][6], tov[N][3], tanhtoc[M][6], zn[N], zsum[N];
    std::memset(toc, 0, sizeof toc);
    std::memset(tov, 0, sizeof tov);
    // initialize messages to checks
    for (int j = 0; j < M; ++j)
        for (int i = 0; i < kNrw[j]; ++i) toc[j][i] = llr[kNm[j][i] - 1];

    int ncnt = 0, nclast = 0;
    for (int i = 0; i < N; ++i) zsum[i] = 0.0f;
    for (int iter = 0; iter <= maxiterations; ++iter) {
        // Update bit log likelihood ratios (tov=0 in iteration 0).
        for (int i = 0; i < N; ++i) {
            zn[i] = llr[i];
            if (apmask[i] != 1) {
                float s = 0.0f;
                for (int kk = 0; kk < kNcw; ++kk) s += tov[i][kk];
                zn[i] = llr[i] + s;
            }
        }
        for (int i = 0; i < N; ++i) zsum[i] = zsum[i] + zn[i];
        if (iter > 0 && iter <= maxosd) std::memcpy(zsave[iter - 1], zsum, sizeof zsum);

        // Check to see if we have a codeword (check before we do any iteration).
        for (int i = 0; i < N; ++i) cw[i] = zn[i] > 0.0f ? 1 : 0;
        int ncheck = 0;
        for (int i = 0; i < M; ++i) {
            int synd = 0;
            for (int r = 0; r < kNrw[i]; ++r) synd += cw[kNm[i][r] - 1];
            if (synd % 2 != 0) ++ncheck;
        }
        if (ncheck == 0 && fst4w::get_crc24(cw, K) == 0) {  // we have a codeword - if crc is good, return it
            std::memcpy(message101, cw, K);
            hard_errors(llr, cw, nharderror, dmin);
            ntype = 1;
            return;
        }

        if (iter > 0) {  // an early stopping criterion
            if (ncheck - nclast < 0) ncnt = 0;  // # of unsatisfied parity checks decreased
            else ++ncnt;
            if (ncnt >= 5 && iter >= 10 && ncheck > 15) break;
        }
        nclast = ncheck;

        // Send messages from bits to check nodes
        for (int j = 0; j < M; ++j) {
            for (int i = 0; i < kNrw[j]; ++i) {
                const int ibj = kNm[j][i];
                toc[j][i] = zn[ibj - 1];
                for (int kk = 0; kk < kNcw; ++kk)  // subtract off what the bit had received from the check
                    if (kMn[ibj - 1][kk] == j + 1) toc[j][i] = toc[j][i] - tov[ibj - 1][kk];
            }
        }

        // send messages from check nodes to variable nodes
        for (int i = 0; i < M; ++i)
            for (int r = 0; r < 6; ++r) tanhtoc[i][r] = std::tanh(-toc[i][r] / 2);
        for (int j = 0; j < N; ++j) {
            for (int i = 0; i < kNcw; ++i) {
                const int ichk = kMn[j][i];  // Mn(:,j) are the checks that include bit j
                float Tmn = 1.0f;
                for (int r = 0; r < kNrw[ichk - 1]; ++r)
                    if (kNm[ichk - 1][r] != j + 1) Tmn = Tmn * tanhtoc[ichk - 1][r];
                tov[j][i] = 2 * platanh(-Tmn);
            }
        }
    }  // bp iterations

    for (int i = 1; i <= maxosd; ++i) {
        float dminosd = 0.0f;
        osd240_101(zsave[i - 1], apmask, message101, cw, nharderror, dminosd);
        if (nharderror > 0) {
            hard_errors(llr, cw, nharderror, dmin);  // based on input llrs
            ntype = 1 + i;
            return;
        }
    }
    ntype = 0;
    nharderror = -1;
}

void Ldpc::osd240_101(const float llr[240], const int8_t apmask[240], int8_t message101[101], int8_t cw_out[240],
                      int& nhardmin, float& dmin) {
    const int k = KEFF;
    const int nt = 40, ntheta = 12, ntau = 14;  // ndeep 3 (nord 1, npre1 1, npre2 1)
    if (gen_.empty()) {
        // The generator for partial CRC cascaded with the LDPC code: the CRC's last 101-k bits cascaded, its first
        // k-77 for error detection.
        for (int i = 1; i <= k; ++i) {
            int8_t m[K] = {}, c[N];
            m[i - 1] = 1;
            if (i <= 77) {
                const int ncrc24 = fst4w::get_crc24(m, K);
                for (int b = k - 77; b < 24; ++b) m[77 + b] = static_cast<int8_t>((ncrc24 >> (23 - b)) & 1);
            }
            encode240_101(m, c);
            Bits row{};
            for (int p = 1; p <= N; ++p)
                if (c[p - 1]) flip(row, p);
            gen_.push_back(row);
        }
    }

    // A sum of x(p)*absrx(p) over p = from..N, x the bits: in order, only the set ones (the others add +0.0 to a sum of
    // non-negative values), unless a value isn't finite.
    float absrx[N + 1];
    bool finite = true;
    auto sum = [&](const Bits& x, int from) {
        float s = 0.0f;
        for (int p = from; p <= N;) {
            if (!finite) {
                s = s + static_cast<float>(get(x, p)) * absrx[p];
                ++p;
                continue;
            }
            const uint64_t w = x[(p - 1) >> 6] >> ((p - 1) & 63);
            if (!w) {
                p = (((p - 1) >> 6) + 1) * 64 + 1;
                continue;
            }
            p += __builtin_ctzll(w);
            s = s + absrx[p];
            ++p;
        }
        return s;
    };

    // base + sum(x, from), or, once it's sure not to be under `limit`, whatever it has got to (the values added are not
    // negative and each step rounds the same way, so neither a sum nor base plus it ever gets less).
    auto sum_under = [&](float base, const Bits& x, int from, float limit) {
        if (!finite) return base + sum(x, from);
        float s = 0.0f;
        int w = (from - 1) >> 6;
        uint64_t b = x[w] & (~uint64_t(0) << ((from - 1) & 63));
        for (;;) {
            for (; b; b &= b - 1) {
                s = s + absrx[(w << 6) + __builtin_ctzll(b) + 1];
                if (!(base + s < limit)) return base + s;
            }
            if (++w == static_cast<int>(x.size())) return base + s;
            b = x[w];
        }
    };

    // The columns in order of decreasing reliability, |llr|.
    int indx[N + 1], indices[N + 1];
    for (int i = 1; i <= N; ++i) {
        absrx[i] = std::fabs(llr[i - 1]);
        finite = finite && std::isfinite(absrx[i]);
    }
    wsprd::indexx(absrx + 1, N, indx + 1);
    for (int i = 1; i <= N; ++i) indices[i] = indx[N + 1 - i];
    Bits g[KEFF + 1];  // g2's columns, genmrb's rows
    for (int r = 1; r <= k; ++r) {
        // (no branches here or in the elimination: on bits as good as random they'd be guessed wrong half the time)
        const Bits& from = gen_[r - 1];
        for (int w = 0, i = 1; i <= N; ++w) {
            uint64_t b = 0;
            for (int at = 0; at < 64 && i <= N; ++at, ++i) b |= uint64_t(get(from, indices[i])) << at;
            g[r][w] = b;
        }
    }
    // Gaussian elimination: the most reliable received bits in positions 1:k, in order of decreasing reliability
    // (more or less).
    for (int id = 1; id <= k; ++id) {
        for (int icol = id; icol <= k + 20; ++icol) {
            if (!get(g[id], icol)) continue;
            if (icol != id) {  // reorder column
                for (int r = 1; r <= k; ++r) {
                    const uint64_t differ = get(g[r], id) != get(g[r], icol);
                    g[r][(id - 1) >> 6] ^= differ << ((id - 1) & 63);
                    g[r][(icol - 1) >> 6] ^= differ << ((icol - 1) & 63);
                }
                std::swap(indices[id], indices[icol]);
            }
            const Bits pivot = g[id];
            for (int r = 1; r <= k; ++r) {
                const uint64_t on = uint64_t(0) - uint64_t(get(g[r], id));
                for (int w = 0; w < 4; ++w) g[r][w] ^= pivot[w] & on;
            }
            g[id] = pivot;
            break;
        }
    }

    // The hard decisions for the k MRB bits define the order 0 message, m0, and its codeword, c0. Codewords made by
    // changing some of m0's bits: the nearest to the received word is the answer.
    Bits hdec{}, fixed{}, c0{};
    for (int i = 1; i <= N; ++i) {
        put(hdec, i, llr[indices[i] - 1] >= 0);
        put(fixed, i, apmask[indices[i] - 1] == 1);
        absrx[i] = std::fabs(llr[indices[i] - 1]);
    }
    for (int i = 1; i <= k; ++i)
        if (get(hdec, i)) c0 = c0 ^ g[i];
    Bits cw = c0;
    nhardmin = count(c0 ^ hdec);
    dmin = sum(c0 ^ hdec, 1);
    auto better = [&](float dd, const Bits& ce) {
        if (dd < dmin) {
            dmin = dd;
            cw = ce;
            nhardmin = count(ce ^ hdec);
        }
    };

    // Order 1, and with the first pre-processing rule each second bit before it: the bit changed (misub's) from k down.
    for (int i0 = k; i0 >= 1; --i0) {
        if (get(fixed, i0)) continue;
        const Bits ce0 = c0 ^ g[i0], e2sub = ce0 ^ hdec;
        Bits mi{};
        flip(mi, i0);
        const float d1 = finite ? absrx[i0] : [&] {  // sum(ieor(me(1:k),hdec(1:k))*absrx(1:k))
            float s = 0.0f;
            for (int i = 1; i <= k; ++i) s = s + static_cast<float>(get(mi, i)) * absrx[i];
            return s;
        }();
        if (__builtin_popcountll(bits_at(e2sub, k + 1, nt)) + 1 <= ntheta) better(sum_under(d1, e2sub, k + 1, dmin), ce0);
        for (int n1 = i0 - 1; n1 >= 1; --n1) {
            if (get(fixed, n1)) continue;
            const Bits e2 = e2sub ^ g[n1];
            if (__builtin_popcountll(bits_at(e2, k + 1, nt)) + 2 > ntheta) continue;
            better(sum_under(d1 + static_cast<float>(get(e2, n1)) * absrx[n1], e2, k + 1, dmin), ce0 ^ g[n1]);
        }
    }

    // The second pre-processing rule: every pair of bits by what they change in the first ntau parity bits (boxit101's
    // tables: first_ and next_ are its fp and np, last_ the end of each list) ...
    first_.assign(size_t(1) << ntau, -1);
    last_.assign(size_t(1) << ntau, -1);
    next_.assign(1, -1);
    i1_.assign(1, -1);
    i2_.assign(1, -1);
    for (int i1 = k; i1 >= 1; --i1) {
        for (int i2 = i1 - 1; i2 >= 1; --i2) {
            const size_t ipat = bits_at(g[i1] ^ g[i2], k + 1, ntau);
            const int npindex = static_cast<int>(next_.size());
            next_.push_back(-1);
            i1_.push_back(i1);
            i2_.push_back(i2);
            if (first_[ipat] < 0) first_[ipat] = npindex;
            else next_[last_[ipat]] = npindex;
            last_[ipat] = npindex;
        }
    }
    // ... and with each single bit changed, the pairs that mend those parity bits, all or all but one (fetchit101: the
    // next pair for the same pattern as last time, or a pattern's first).
    size_t lastpat = ~size_t(0);
    int inext = -1;
    for (int i0 = k; i0 >= 1; --i0) {
        const Bits ce0 = c0 ^ g[i0];
        const size_t e2sub = bits_at(ce0 ^ hdec, k + 1, ntau);
        for (int i2 = 0; i2 <= ntau; ++i2) {
            const size_t ipat = i2 ? e2sub ^ size_t(1) << (i2 - 1) : e2sub;
            for (;;) {
                const int at = lastpat != ipat ? first_[ipat] : inext;
                inext = at > 0 ? next_[at] : -1;
                lastpat = ipat;
                if (at <= 0) break;
                const int in1 = i1_[at], in2 = i2_[at];
                if (in1 == i0 || in2 == i0 || get(fixed, i0) || get(fixed, in1) || get(fixed, in2)) break;
                const Bits ce = ce0 ^ g[in1] ^ g[in2];
                better(sum_under(0.0f, ce ^ hdec, 1, dmin), ce);
            }
        }
    }

    // Re-order the codeword to [message bits][parity bits] format.
    for (int i = 1; i <= N; ++i) cw_out[indices[i] - 1] = get(cw, i);
    std::memcpy(message101, cw_out, K);
    if (fst4w::get_crc24(message101, K) != 0) nhardmin = -nhardmin;
}

}  // namespace fst4
