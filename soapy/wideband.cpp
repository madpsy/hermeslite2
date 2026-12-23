// The wideband receiver (see wideband.h).
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "wideband.h"
#include "stdout.h"         // wb_block_samples

#include <algorithm>
#include <cmath>
#include <cstring>

// ---------------------------------------------------------------------------------------------------- the ring
WideRing::WideRing(size_t samples) : mask_(samples - 1), buf_(new int16_t[samples]) {}

void WideRing::zeros(size_t n) {
    const uint64_t h = head_.load(std::memory_order_relaxed);
    const size_t at = size_t(h) & mask_, a = std::min(n, mask_ + 1 - at);
    std::memset(&buf_[at], 0, a * 2);
    std::memset(&buf_[0], 0, (n - a) * 2);
    head_ = h + n;
}

void WideRing::put(uint64_t tick, int64_t gap, const uint8_t *words, int nw, int bits) {
    const size_t n = size_t(wb_block_samples(bits));
    if (gap < 0 || gap > MAX_GAP) { broken_ = true; gap = 0; }
    if (broken_) gap = 0;
    uint64_t h = head_.load(std::memory_order_relaxed);
    if (mask_ + 1 - size_t(h - tail_.load(std::memory_order_acquire)) < n + size_t(gap)) {
        over_ = true;
        broken_ = true;
        return;
    }
    if (over_.load(std::memory_order_relaxed)) return;      // (until the reader has seen it)
    if (broken_) {
        std::lock_guard<std::mutex> l(mu_);
        next_.push_back({h, tick});
        breaks_++;
        broken_ = false;
    } else if (gap) {
        zeros(size_t(gap));
        h += uint64_t(gap);
    }
    const size_t at = size_t(h) & mask_;
    if (mask_ + 1 - at >= n) {
        unpack_s16(&buf_[at], words, nw, bits);
    } else {
        int16_t t[1024];
        unpack_s16(t, words, nw, bits);
        const size_t a = mask_ + 1 - at;
        std::memcpy(&buf_[at], t, a * 2);
        std::memcpy(&buf_[0], t + a, (n - a) * 2);
    }
    head_ = h + n;
}

void WideRing::skip_all() {
    tail_.store(head_.load(), std::memory_order_release);
    over_.store(false, std::memory_order_release);
}

size_t WideRing::ready() {
    uint64_t t = tail_.load(std::memory_order_relaxed), end = head_.load(std::memory_order_acquire);
    if (breaks_.load(std::memory_order_acquire)) {
        std::lock_guard<std::mutex> l(mu_);
        while (!next_.empty()) {
            const Seg &n = next_.front();
            // (too few left of the old run to be of use: on to the next)
            if (n.at > t && have_seg_ && n.at - t >= BLOCK) { end = n.at; break; }
            if (n.at > t) { t = n.at; tail_.store(t, std::memory_order_release); }
            seg_ = n;
            have_seg_ = true;
            next_.pop_front();
            breaks_--;
        }
    }
    return have_seg_ ? size_t(end - t) : 0;
}

const int16_t *WideRing::at(size_t n) {
    const size_t p = size_t(tail_.load(std::memory_order_relaxed)) & mask_, a = mask_ + 1 - p;
    if (a >= n) return &buf_[p];
    std::memcpy(tmp_, &buf_[p], a * 2);
    std::memcpy(tmp_ + a, &buf_[0], (n - a) * 2);
    return tmp_;
}

// ---------------------------------------------------------------------------------------------------- the filters
namespace {

double bessel0(double x) {
    double s = 1, t = 1;
    for (int k = 1; k < 60; k++) { t *= (x / 2 / k) * (x / 2 / k); s += t; }
    return s;
}

// One side of a half-band filter with 4k - 1 taps, twice its usual gain (a real tone keeps its amplitude in I/Q; for
// complex samples: `gain` 0.5): the taps 1, 3, 5... from the middle, whose own is `gain` * 1.
std::vector<float> half_band(int k, double atten, double gain) {
    const double beta = atten > 50 ? 0.1102 * (atten - 8.7) : 0.5842 * std::pow(atten - 21, 0.4) + 0.07886 * (atten - 21);
    std::vector<double> g(static_cast<size_t>(k));
    double sum = 0;
    for (int j = 0; j < k; j++) {
        const double n = 2 * j + 1, r = n / (2 * k);
        g[size_t(j)] = 2 * std::sin(M_PI * n / 2) / (M_PI * n) * bessel0(beta * std::sqrt(1 - r * r)) / bessel0(beta);
        sum += 2 * g[size_t(j)];
    }
    std::vector<float> f;
    for (double v : g) f.push_back(float(v / sum * gain));      // (the sides' sum: the middle tap, so that DC's image is nil)
    return f;
}
int pairs(double atten, double width) {                         // width: of the transition, of the rate it runs at
    return std::max(4, int(std::ceil(((atten - 7.95) / (14.36 * width) + 2) / 4)));
}

// The loops that take the time, for vectors of V floats: four at a time, enough to keep the processor's multipliers busy
// and few enough for its registers. V = 4 anywhere, 8 with AVX2.
#define INLINE inline __attribute__((always_inline))
template <int V> struct Vec {
    typedef float f __attribute__((vector_size(V * 4), aligned(4), may_alias));
    typedef int32_t i __attribute__((vector_size(V * 4), aligned(2), may_alias));
};

// y[r] = sum over j < used of g[j] (e[r + k - 1 - j] + e[r + k + j]), r < n (a multiple of 32)
template <int V> INLINE void fir_v(const float *__restrict e, const float *__restrict g, int k, int used, float *__restrict y, size_t n) {
    typedef typename Vec<V>::f vf;
    for (size_t r = 0; r < n; r += 4 * V) {
        const float *a = e + r + k - 1, *b = e + r + k;
        vf s0 = {}, s1 = {}, s2 = {}, s3 = {};
        for (int j = 0; j < used; j++, a--, b++) {
            const float c = g[j];
            s0 += c * (*reinterpret_cast<const vf *>(a) + *reinterpret_cast<const vf *>(b));
            s1 += c * (*reinterpret_cast<const vf *>(a + V) + *reinterpret_cast<const vf *>(b + V));
            s2 += c * (*reinterpret_cast<const vf *>(a + 2 * V) + *reinterpret_cast<const vf *>(b + 2 * V));
            s3 += c * (*reinterpret_cast<const vf *>(a + 3 * V) + *reinterpret_cast<const vf *>(b + 3 * V));
        }
        *reinterpret_cast<vf *>(y + r) = s0;
        *reinterpret_cast<vf *>(y + r + V) = s1;
        *reinterpret_cast<vf *>(y + r + 2 * V) = s2;
        *reinterpret_cast<vf *>(y + r + 3 * V) = s3;
    }
}

// n pairs of samples times (-j)^k: 1, -j, -1, j. The even ones (real) to e, the odd ones (imaginary) to o. (A pair is
// one 32-bit lane: the even sample is its low half)
template <int V> INLINE void split_v(const int16_t *__restrict x, float *__restrict e, float *__restrict o, size_t n) {
    typedef typename Vec<V>::f vf;
    typedef typename Vec<V>::i vi;
    vf se, so;
    for (int k = 0; k < V; k++) { se[k] = (k & 1 ? -1.0f : 1.0f) / 65536 / 32768; so[k] = -se[k]; }
    for (size_t k = 0; k < n; k += V) {
        const vi w = *reinterpret_cast<const vi *>(x + 2 * k);
        *reinterpret_cast<vf *>(e + k) = __builtin_convertvector(w << 16, vf) * se;
        *reinterpret_cast<vf *>(o + k) = __builtin_convertvector(w & -65536, vf) * so;
    }
}

// (i, q) times (c, s) times (ri, rq)
template <int V> INLINE void turn_v(float *__restrict i, float *__restrict q, const float *__restrict ri, const float *__restrict rq,
                                    float c, float s, size_t n) {
    typedef typename Vec<V>::f vf;
    for (size_t k = 0; k < n; k += V) {
        const vf a = *reinterpret_cast<const vf *>(ri + k), b = *reinterpret_cast<const vf *>(rq + k);
        const vf x = *reinterpret_cast<const vf *>(i + k), y = *reinterpret_cast<const vf *>(q + k);
        const vf wi = c * a - s * b, wq = c * b + s * a;
        *reinterpret_cast<vf *>(i + k) = x * wi - y * wq;
        *reinterpret_cast<vf *>(q + k) = x * wq + y * wi;
    }
}

struct Loops {
    void (*fir)(const float *, const float *, int, int, float *, size_t);
    void (*split)(const int16_t *, float *, float *, size_t);
    void (*turn)(float *, float *, const float *, const float *, float, float, size_t);
};
void fir4(const float *e, const float *g, int k, int used, float *y, size_t n) { fir_v<4>(e, g, k, used, y, n); }
void split4(const int16_t *x, float *e, float *o, size_t n) { split_v<4>(x, e, o, n); }
void turn4(float *i, float *q, const float *ri, const float *rq, float c, float s, size_t n) { turn_v<4>(i, q, ri, rq, c, s, n); }
#if defined(__x86_64__)
#define AVX2 __attribute__((target("avx2,fma")))
AVX2 void fir8(const float *e, const float *g, int k, int used, float *y, size_t n) { fir_v<8>(e, g, k, used, y, n); }
AVX2 void split8(const int16_t *x, float *e, float *o, size_t n) { split_v<8>(x, e, o, n); }
AVX2 void turn8(float *i, float *q, const float *ri, const float *rq, float c, float s, size_t n) { turn_v<8>(i, q, ri, rq, c, s, n); }
#endif
const Loops &loops() {
    static const Loops l = [] {
#if defined(__x86_64__)
        __builtin_cpu_init();
        if (__builtin_cpu_supports("avx2") && __builtin_cpu_supports("fma")) return Loops{fir8, split8, turn8};
#endif
        return Loops{fir4, split4, turn4};
    }();
    return l;
}

}  // namespace

WideChain::WideChain() {
    const size_t n = BLOCK / 2;
    e_.resize(2 * K0 - 1 + n);
    o_.resize(2 * K0 - 1 + n);
    i_.resize(n);
    q_.resize(n);
    ri_.resize(ROT);
    rq_.resize(ROT);
    set(2, WIDE_CENTRE, 0);
}

void WideChain::set(int d, double hz, double ppm) {
    const double fs = 76.8e6;
    if (d == 2) hz = WIDE_CENTRE;
    // the first filter: as long as the distance of the wanted band from 0 and 38.4 MHz asks, where images fold over
    const double half_width = d == 2 ? WIDE_FLAT / 2 : 0.5 * fs / d;
    const double room = std::max(0.0, std::min(hz, fs / 2 - hz) - half_width);
    used0_ = std::min(K0, pairs(85, 2 * room / fs + 1e-9));
    g0_ = half_band(used0_, used0_ < K0 ? 85 : 72, 1.0);
    inc_ = 0;
    if (d != 2) {
        const double turn = (hz / (1 + ppm * 1e-6) - WIDE_CENTRE) / fs;
        inc_ = uint64_t(int64_t(std::llround(turn * 18446744073709551616.0 / 4)) * 4);
        for (size_t k = 0; k < ROT; k++) {
            const double a = -2 * M_PI * double(int64_t(inc_ * 2 * k)) / 18446744073709551616.0;
            ri_[k] = float(std::cos(a));
            rq_[k] = float(std::sin(a));
        }
    }
    if (d != d_ || delay_ == 0) {
        d_ = d;
        halves_.clear();
        delay_ = 2 * uint64_t(K0) - 1;
        size_t n = BLOCK / 4;
        for (int s = 4; s <= d; s *= 2, n /= 2) {
            const int k = pairs(85, 0.5 - 2 * 0.4 * (double(s) / 2 / d));   // what the last rate's middle 80 % needs
            Half h;
            h.n = n;
            h.g = half_band(k, 85, 0.5);
            for (std::vector<float> *v : {&h.ie, &h.io, &h.qe, &h.qo}) v->resize(size_t(2 * k - 1) + n);
            h.i.resize(n);
            h.q.resize(n);
            delay_ += uint64_t(2 * k - 1) * uint64_t(s / 2);
            halves_.push_back(std::move(h));
        }
        reset();
    }
}

void WideChain::reset() {
    std::fill(e_.begin(), e_.end(), 0.0f);
    std::fill(o_.begin(), o_.end(), 0.0f);
    for (Half &h : halves_)
        for (std::vector<float> *v : {&h.ie, &h.io, &h.qe, &h.qo}) std::fill(v->begin(), v->end(), 0.0f);
}

void WideChain::first_stage(const int16_t *x) {
    const size_t n = BLOCK / 2, hist = 2 * K0 - 1;
    std::memmove(&e_[0], &e_[n], hist * sizeof(float));
    std::memmove(&o_[0], &o_[n], hist * sizeof(float));
    loops().split(x, &e_[hist], &o_[hist], n);
    loops().fir(&e_[0], &g0_[0], K0, used0_, &i_[0], n);
    std::memcpy(&q_[0], &o_[K0 - 1], n * sizeof(float));
}

void WideChain::mix(uint64_t tick) {        // tick: i_[0]'s
    for (size_t b = 0; b < BLOCK / 2; b += ROT, tick += 2 * ROT) {
        const double a = -2 * M_PI * double(int64_t(inc_ * tick)) / 18446744073709551616.0;
        loops().turn(&i_[b], &q_[b], &ri_[0], &rq_[0], float(std::cos(a)), float(std::sin(a)), ROT);
    }
}

void WideChain::half(Half &h, const float *__restrict i, const float *__restrict q) {
    const int k = int(h.g.size());
    const size_t hist = size_t(2 * k - 1), n = h.n;
    for (std::vector<float> *v : {&h.ie, &h.io, &h.qe, &h.qo}) std::memmove(&(*v)[0], &(*v)[n], hist * sizeof(float));
    float *__restrict ie = &h.ie[hist], *__restrict io = &h.io[hist], *__restrict qe = &h.qe[hist], *__restrict qo = &h.qo[hist];
    for (size_t m = 0; m < n; m++) {
        ie[m] = i[2 * m];
        io[m] = i[2 * m + 1];
        qe[m] = q[2 * m];
        qo[m] = q[2 * m + 1];
    }
    loops().fir(&h.ie[0], &h.g[0], k, k, &h.i[0], n);
    loops().fir(&h.qe[0], &h.g[0], k, k, &h.q[0], n);
    float *__restrict yi = &h.i[0], *__restrict yq = &h.q[0];
    const float *__restrict ci = &h.io[size_t(k - 1)], *__restrict cq = &h.qo[size_t(k - 1)];
    for (size_t m = 0; m < n; m++) {
        yi[m] += 0.5f * ci[m];
        yq[m] += 0.5f * cq[m];
    }
}

void WideChain::run(const int16_t *x, uint64_t tick, const float **i, const float **q) {
    first_stage(x);
    *i = &i_[0];
    *q = &q_[0];
    if (d_ == 2) return;
    mix(tick - (2 * uint64_t(K0) - 1));
    for (Half &h : halves_) {
        half(h, *i, *q);
        *i = &h.i[0];
        *q = &h.q[0];
    }
}
