// FST4 decoding (fst4.h): WSJT-X lib/fst4_decode.f90's decode with iwspr=0, and genfst4.f90's
// get_fst4_tones_from_bits, at 567ad29ce, line for line, as fst4w.cpp has it with iwspr=1.
//
// Steven Franke, K9AN, and Joe Taylor, K1JT, WSJT-X (GNU GPL v3), and so is this.
#include "fst4.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <vector>

#include "fst4_ldpc.h"
#include "fst4w_frontend.h"
#include "packjt77.h"

namespace fst4 {

namespace {

using fst4w::cfloat;

constexpr int NN = 160, ND = 120;

std::string trim(std::string s) {
    s.erase(s.find_last_not_of(' ') + 1);
    return s;
}
std::string pad(const std::string& s, size_t n) { return (s + std::string(n, ' ')).substr(0, n); }

constexpr int8_t rvec[77] = {0, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0, 0, 1, 1, 0,
                             1, 1, 0, 1, 0, 0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 1, 1, 1,
                             1, 0, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0, 1, 1, 1, 1, 1, 0, 0, 0, 1, 0, 1};
constexpr int8_t mcq[29] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0};
constexpr int8_t mrrr[19] = {0, 1, 1, 1, 1, 1, 1, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 1};
constexpr int8_t m73[19] = {0, 1, 1, 1, 1, 1, 1, 0, 1, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1};
constexpr int8_t mrr73[19] = {0, 1, 1, 1, 1, 1, 1, 0, 0, 1, 1, 1, 0, 1, 0, 1, 0, 0, 1};

// iaptype
//   1        CQ     ???    ???           (29 ap bits)
//   2        MyCall ???    ???           (29 ap bits)
//   3        MyCall DxCall ???           (58 ap bits)
//   4        MyCall DxCall RRR           (77 ap bits)
//   5        MyCall DxCall 73            (77 ap bits)
//   6        MyCall DxCall RR73          (77 ap bits)
constexpr int nappasses[6] = {2, 2, 2, 2, 2, 3};  // # of decoding passes for QSO states 0-5
constexpr int naptypes[6][4] = {{1, 2, 0, 0}, {2, 3, 0, 0}, {2, 3, 0, 0}, {3, 6, 0, 0}, {3, 6, 0, 0}, {3, 1, 2, 0}};

// get_fst4_tones_from_bits(msgbits, i4tone, iwspr=0).
void tones_from_bits(const int8_t message101[101], int itone[NN]) {
    static const int isyncword1[8] = {0, 1, 3, 2, 1, 0, 2, 3};
    static const int isyncword2[8] = {2, 3, 1, 0, 3, 2, 0, 1};
    static const int gray[4] = {0, 1, 3, 2};  // Grayscale mapping: 00 0, 01 1, 11 2, 10 3
    int8_t codeword[240];
    encode240_101(message101, codeword);
    int itmp[ND];
    for (int i = 0; i < ND; ++i) itmp[i] = gray[codeword[2 * i + 1] + 2 * codeword[2 * i]];
    for (int i = 0; i < 8; ++i) {
        itone[i] = isyncword1[i];
        itone[38 + i] = isyncword2[i];
        itone[76 + i] = isyncword1[i];
        itone[114 + i] = isyncword2[i];
        itone[152 + i] = isyncword1[i];
    }
    for (int i = 0; i < 30; ++i) {
        itone[8 + i] = itmp[i];
        itone[46 + i] = itmp[30 + i];
        itone[84 + i] = itmp[60 + i];
        itone[122 + i] = itmp[90 + i];
    }
}

}  // namespace

struct Decoder::Impl {
    fst4w::Frontend fe;
    Ldpc ldpc;
    packjt77::Packjt77 pack;
    // fst4_decode's SAVEd locals.
    float fcbest = 0.0f;
    std::string mycall0 = pad("", 12), hiscall0 = pad("", 12);
    std::array<int, 240> apbits{};  // (static: 0 until a call is set)

    void set_apbits(const std::string& mycall, const std::string& hiscall);
    template <class Sample>
    void decode(Sample* iwave, int nutc, const Options& o, const std::function<void(const Result&)>& on_result);
};

// The a priori bits of "MyCall DxCall RR73", as +1 and -1; the first of a call's 99 when it's none, or not standard.
void Decoder::Impl::set_apbits(const std::string& mycall, const std::string& hiscall) {
    if (mycall == mycall0 && hiscall == hiscall0) return;
    apbits.fill(0);
    apbits[0] = 99;
    apbits[29] = 99;
    if (trim(mycall).size() >= 3) {
        // (mycall for a dummy hiscall: it won't be hashed)
        const bool nohiscall = trim(hiscall).size() < 3;
        const std::string msg = pad(trim(mycall) + " " + trim(nohiscall ? mycall : hiscall) + " RR73", 37);
        const auto p = pack.pack77(msg);
        const auto u = pack.unpack77(p.c77.c_str(), 1);
        if (p.i3 == 1 && u.ok && u.msg == msg) {
            for (int i = 0; i < 77; ++i) apbits[i] = 2 * (((p.c77[i] - '0') + rvec[i]) % 2) - 1;
            if (nohiscall) apbits[29] = 99;
        }
    }
    mycall0 = mycall;
    hiscall0 = hiscall;
}

template <class Sample>
void Decoder::Impl::decode(Sample* iwave, int nutc, const Options& o,
                           const std::function<void(const Result&)>& on_result) {
    const std::string mycall = pad(o.mycall, 12), hiscall = pad(o.hiscall, 12);
    pack.set_calls(mycall, hiscall);
    set_apbits(mycall, hiscall);

    const fst4w::Period P = fst4w::Period::of(o.ntrperiod);
    const int hmod = 1;
    const int nsps = P.nsps, ndown = P.ndown, nfft1 = P.nfft1, nfft2 = P.nfft2, nss = P.nss, nspsec = P.nspsec;
    const float fs2 = P.fs2, baud = P.baud, sigbw = P.sigbw;

    fst4w::FftwVec<float> c_bigfft(2 * static_cast<size_t>(nfft1 / 2 + 1), 0.0f);
    fst4w::FftwVec<cfloat> c2(static_cast<size_t>(nfft2));
    std::vector<cfloat> cframe(160 * static_cast<size_t>(nss));

    const int ndepth = o.ndepth & 3;
    const int nblock = 4, jittermax = ndepth == 1 ? 0 : 2;

    // Noise blanker setup
    const int ndropmax = 1;
    const bool single_decode = (o.nexp_decode & 32) != 0;
    int npct = 0;
    const int nb = o.nexp_decode / 256 - 3;
    if (nb >= 0) npct = nb;
    int inb1 = 20, inb2 = 5;
    if (nb == -1) inb2 = 5;       // Try NB = 0, 5, 10, 15, 20%
    else if (nb == -2) inb2 = 2;  // Try NB = 0, 2, 4,... 20%
    else if (nb == -3) inb2 = 1;  // Try NB = 0, 1, 2,... 20%
    else inb1 = 0;                // Fixed NB value, 0 to 25%

    // The signal search window, and the noise baseline's, 100 Hz wider.
    const float fa = static_cast<float>(std::max(100, static_cast<int>(std::lround(static_cast<float>(o.nfa) + 1.5f * baud))));
    const float fb = static_cast<float>(std::min(4800, static_cast<int>(std::lround(static_cast<float>(o.nfb) + 1.5f * baud))));
    const int nfa = std::max(100, o.nfa - 100), nfb = std::min(4800, o.nfb + 100);
    const float fqso = static_cast<float>(o.nfqso) + 1.5f * baud;

    std::vector<std::string> decodes;
    std::vector<float> candidates0(200 * 5), bitmetrics(320 * 4), s4(4 * NN), llrs(240 * 4), llr(240);
    auto C = [&](int i, int j) -> float& { return candidates0[(j - 1) * 200 + (i - 1)]; };
    int8_t cw[240] = {}, message101[101] = {};
    int ncand = 0;

    for (int inb = 0; inb <= inb1; inb += inb2) {
        if (nb < 0) npct = inb;  // we are looping over blanker settings
        fst4w::blanker(iwave, nfft1, ndropmax, npct, c_bigfft.data());
        // The big fft is done once and is used for calculating the smoothed spectrum
        // and also for downconverting/downsampling each candidate.
        fst4w::fft_r2c_inplace(c_bigfft.data(), nfft1);
        const int nsyncoh = 8;
        const float minsync = o.ntrperiod == 15 ? 1.15f : 1.20f;

        // Get first approximation of candidate frequencies
        if (!fst4w::get_candidates_fst4(c_bigfft.data(), nfft1, nsps, hmod, P.fs, fa, fb, nfa, nfb, minsync, ncand,
                                        candidates0.data()))
            ncand = 0;  // the reference's ncand is then whatever it held: baseline <= 0 cannot follow its RMS check
        int isbest = 0;
        for (int icand = 1; icand <= ncand; ++icand) {
            const float fc0 = C(icand, 1);
            // blanker loop only near nfqso
            if (nb < 0 && npct != 0 && std::fabs(fc0 - fqso) > static_cast<float>(o.ntol)) continue;
            fst4w::fst4_downsample(c_bigfft.data(), nfft1, ndown, fc0, sigbw, c2.data());
            float sbest = 0.0f;
            fe.fst4_sync_search(c2.data(), nfft2, hmod, fs2, nss, o.ntrperiod, nsyncoh, o.emedelay, sbest, fcbest, isbest);
            C(icand, 3) = fc0 + fcbest;
            C(icand, 4) = static_cast<float>(isbest);
        }

        // remove duplicate candidates
        for (int icand = 1; icand <= ncand; ++icand) {
            const float fc = C(icand, 3);
            isbest = static_cast<int>(std::lround(C(icand, 4)));
            for (int ic2 = icand + 1; ic2 <= ncand; ++ic2) {
                const float fc2 = C(ic2, 3);
                const int isbest2 = static_cast<int>(std::lround(C(ic2, 4)));
                if (fc2 > 0.0f && std::fabs(fc2 - fc) < 0.10f * baud && std::abs(isbest2 - isbest) <= 2) C(ic2, 3) = -1;
            }
        }
        // ... and unless single decode is asked for, those within 20 Hz of nfqso go to the top of the list.
        std::vector<int> order;
        for (const bool near : {true, false}) {
            for (int i = 1; i <= ncand; ++i) {
                if (!(C(i, 3) > 0)) continue;
                const bool close = std::fabs(C(i, 3) - fqso) <= 20.0f;
                if (single_decode ? near : close == near) order.push_back(i);
            }
        }

        int icand = 0;
        for (const int at : order) {
            ++icand;
            const float csync = C(at, 2), fc_synced = C(at, 3), base = C(at, 5);
            isbest = static_cast<int>(std::lround(C(at, 4)));
            float xdt = static_cast<float>(isbest - nspsec) / fs2;
            if (o.ntrperiod == 15) xdt = (static_cast<float>(isbest) - static_cast<float>(nspsec) / 2.0f) / fs2;
            fst4w::fst4_downsample(c_bigfft.data(), nfft1, ndown, fc_synced, sigbw, c2.data());

            bool next_candidate = false;
            for (int ijitter = 0; ijitter <= jittermax && !next_candidate; ++ijitter) {
                const int ioffset = ijitter == 0 ? 0 : ijitter == 1 ? 1 : -1;
                const int is0 = isbest + ioffset;
                const int iend = is0 + 160 * nss - 1;
                if (is0 < 0 || iend > nfft2 - 1) continue;
                std::copy(c2.begin() + is0, c2.begin() + iend + 1, cframe.begin());
                std::fill(bitmetrics.begin(), bitmetrics.end(), 0.0f);
                int nsync_qual = 0;
                bool badsync = false;
                fe.get_fst4_bitmetrics(cframe.data(), nss, bitmetrics.data(), s4.data(), nsync_qual, badsync);
                if (badsync) continue;

                for (int il = 0; il < 4; ++il)
                    for (int g = 0; g < 4; ++g)
                        std::copy_n(&bitmetrics[il * 320 + 16 + 76 * g], 60, &llrs[il * 240 + 60 * g]);
                float apmag = 0.0f;
                for (int i = 0; i < 240; ++i) apmag = std::max(apmag, std::fabs(llrs[3 * 240 + i]));
                apmag = apmag * 1.1f;
                int ntmax = nblock + nappasses[o.nqsoprogress];
                if (o.lapcqonly) ntmax = nblock + 1;
                if (ndepth == 1) ntmax = nblock;  // no ap for ndepth=1

                for (int itry = 1; itry <= ntmax; ++itry) {
                    std::copy_n(&llrs[(std::min(itry, nblock) - 1) * 240], 240, llr.begin());
                    int8_t apmask[240] = {};
                    int iaptype = 0;
                    if (itry > nblock) {  // do ap passes, on the largest blocksize
                        iaptype = o.lapcqonly ? 1 : naptypes[o.nqsoprogress][itry - nblock - 1];
                        if (iaptype >= 2 && apbits[0] > 1) continue;   // No, or nonstandard, mycall
                        if (iaptype >= 3 && apbits[29] > 1) continue;  // No, or nonstandard, dxcall
                        auto known = [&](int from, int n, auto bit) {
                            for (int i = 0; i < n; ++i) {
                                apmask[from + i] = 1;
                                llr[from + i] = apmag * static_cast<float>(bit(i));
                            }
                        };
                        auto scrambled = [&](const int8_t* m, int from) {
                            return [m, from](int i) { return 2 * ((m[i] + rvec[from + i]) % 2) - 1; };
                        };
                        if (iaptype == 1) known(0, 29, scrambled(mcq, 0));
                        else known(0, iaptype == 2 ? 29 : 58, [&](int i) { return apbits[i]; });
                        if (iaptype == 4) known(58, 19, scrambled(mrrr, 58));
                        if (iaptype == 5) known(58, 19, scrambled(m73, 58));
                        if (iaptype == 6) known(58, 19, scrambled(mrr73, 58));
                    }

                    float dmin = 0.0f;
                    int nharderrors = -1, ntype = 0;
                    ldpc.decode240_101(llr.data(), apmask, message101, cw, ntype, nharderrors, dmin);
                    if (std::count(cw, cw + 240, 1) == 0) continue;
                    // (a word that failed its CRC too: the calls in it go into packjt77's tables all the same)
                    char c77[78] = {};
                    for (int i = 0; i < 77; ++i) c77[i] = static_cast<char>('0' + (message101[i] + rvec[i]) % 2);
                    const auto u = pack.unpack77(c77, 1);
                    if (nharderrors < 0 || !u.ok) continue;

                    next_candidate = true;
                    if (std::find(decodes.begin(), decodes.end(), u.msg) != decodes.end()) break;
                    decodes.push_back(u.msg);

                    int itone[NN];
                    tones_from_bits(message101, itone);
                    float xsig = 0.0f;
                    for (int i = 0; i < NN; ++i) xsig = xsig + s4[i * 4 + itone[i]];
                    float snr_calfac;
                    switch (o.ntrperiod) {
                    case 15: snr_calfac = 800.0f; break;
                    case 30: snr_calfac = 600.0f; break;
                    case 120: snr_calfac = 390.0f; break;
                    case 300: snr_calfac = 340.0f; break;
                    case 900:
                    case 1800: snr_calfac = 320.0f; break;
                    default: snr_calfac = 430.0f;
                    }
                    const float arg = snr_calfac * xsig / base - 1.0f;
                    float xsnr = -99.9f;
                    if (arg > 0.0f) {
                        // (10*log10(1.46/2500) folded at compile time, as in fst4w.cpp)
                        static const float c1 = 10.0f * static_cast<float>(std::log10(static_cast<double>(1.46f / 2500.0f)));
                        xsnr = 10.0f * std::log10(arg) + c1 + 10.0f * std::log10(8200.0f / static_cast<float>(nsps));
                    }

                    Result res;
                    res.nutc = nutc;
                    res.nsnr = static_cast<int>(std::lround(xsnr));
                    res.xdt = xdt;
                    res.fsig = fc_synced - 1.5f * baud;
                    res.msg = u.msg;
                    res.nap = iaptype;
                    res.ntrperiod = o.ntrperiod;
                    // fst4_decodes.dat's fields
                    for (int i = 0; i < 240; ++i) {
                        const int x = (llrs[i] >= 0.0f ? 1 : 0) ^ cw[i];
                        res.nhp += x;  // hard errors wrt N=1 soft symbols
                        res.hd = res.hd + static_cast<float>(x) * std::fabs(llrs[i]);
                    }
                    res.icand = icand;
                    res.itry = itry;
                    res.nsyncoh = nsyncoh;
                    res.iaptype = iaptype;
                    res.ijitter = ijitter;
                    res.npct = npct;
                    res.ntype = ntype;
                    res.keff = 91;
                    res.nsync_qual = nsync_qual;
                    res.nharderrors = nharderrors;
                    res.dmin = dmin;
                    res.csync = csync;
                    res.xsnr = xsnr;
                    on_result(res);
                    break;
                }  // metrics
            }  // istart jitter
        }  // candidate list
    }  // noise blanker loop
}

Decoder::Decoder() : d_(new Impl) {}
Decoder::~Decoder() = default;

void Decoder::decode(int16_t* iwave, int nutc, const Options& o, const std::function<void(const Result&)>& on_result) {
    d_->decode(iwave, nutc, o, on_result);
}
void Decoder::decode(float* iwave, int nutc, const Options& o, const std::function<void(const Result&)>& on_result) {
    d_->decode(iwave, nutc, o, on_result);
}

}  // namespace fst4
