// The radio's wideband stream (receive-only gateware: the ADC's own samples, 76.8 MS/s real) made into one receiver of
// 38.4 MS/s down to 1.2 MS/s, I/Q.
//
//   rx thread -> WideRing (int16, gaps filled with zeros) -> the program's own thread: WideChain -> its buffers
//
// The rx thread only unpacks, so that it never keeps the socket waiting; the filters run in readStream.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <deque>
#include <memory>
#include <mutex>
#include <vector>

constexpr int WIDE_D[] = {64, 32, 16, 8, 4, 2};     // ADC ticks a sample: 1.2, 2.4, 4.8, 9.6, 19.2, 38.4 MS/s
constexpr double WIDE_CENTRE = 19.2e6;              // the whole band's: the only one at 38.4 MS/s
constexpr double WIDE_FLAT = 36.8e6;                // of it, flat and free of images

// One writer, one reader, no locks but at a break in the samples. Each sample has its ADC tick.
class WideRing {
  public:
    explicit WideRing(size_t samples);              // a power of two
    static constexpr int64_t MAX_GAP = 23040000;    // 0.3 s: a longer break isn't filled

    // ---- the rx thread
    // A block of `bits`-bit samples, `gap` samples after the one before it (-1: after a break). The reader too far
    // behind: it is dropped, and over() is true.
    void put(uint64_t tick, int64_t gap, const uint8_t *words, int nw, int bits);
    // true once when the reader waits and has what it waits for (or should look)
    bool wake() {
        const size_t n = need_.load();
        if (!n || (size_t(head_.load() - tail_.load(std::memory_order_relaxed)) < n && !over_.load())) return false;
        need_ = 0;
        return true;
    }

    // ---- the reader
    bool over() const { return over_.load(std::memory_order_acquire); }
    void skip_all();                                // goes on from now (after over())
    size_t ready();                                 // samples that follow on from each other at the read point
    size_t total() const { return size_t(head_.load() - tail_.load(std::memory_order_relaxed)); }
    uint64_t tick() const { return seg_.tick + (tail_.load(std::memory_order_relaxed) - seg_.at); }
    uint64_t run() const { return seg_.at; }        // changes at a break
    const int16_t *at(size_t n);                    // the next n (<= ready(), <= BLOCK), in one piece
    void take(size_t n) { tail_.store(tail_.load(std::memory_order_relaxed) + n, std::memory_order_release); }
    void want(size_t n) { need_ = n; }              // before waiting: how many it waits for (0: not waiting)
    static constexpr size_t BLOCK = 4096;

  private:
    struct Seg { uint64_t at = 0, tick = 0; };
    void zeros(size_t n);
    size_t mask_;
    std::unique_ptr<int16_t[]> buf_;
    std::atomic<uint64_t> head_{0}, tail_{0};
    std::atomic<size_t> need_{0};
    std::atomic<bool> over_{false};
    bool broken_ = true;                            // (rx) the next block starts a new run
    std::atomic<int> breaks_{0};                    // runs in next_
    std::mutex mu_;                                 // guards next_
    std::deque<Seg> next_;
    Seg seg_;                                       // (reader)
    bool have_seg_ = false;
    int16_t tmp_[BLOCK];
};

// The filters. A real sample x[n] times (-j)^n puts 19.2 MHz at zero; a half-band filter then leaves every other
// sample, 38.4 MS/s of I/Q: I needs only the even samples (a symmetrical FIR), Q is the odd ones as they are. Below
// that rate an oscillator puts the wanted frequency at zero and more half-band filters halve the rate each. Everything
// is locked to the ADC's tick count: a sample's phase depends on its tick alone.
class WideChain {
  public:
    static constexpr size_t BLOCK = WideRing::BLOCK;
    WideChain();
    void set(int d, double hz, double ppm);         // d ticks a sample, centred on hz
    void reset();                                   // the samples to come don't follow on from the last
    int d() const { return d_; }
    size_t out() const { return BLOCK / size_t(d_); }       // samples a block makes
    // the tick a block's first output sample belongs to, for a block that starts at `tick`
    uint64_t first(uint64_t tick) const { return tick - delay_; }
    // after reset(): the first samples out, made while the filters fill
    size_t settle() const { return size_t(2 * delay_ / uint64_t(d_)) + 1; }
    // BLOCK samples from `tick` (a multiple of 4) on -> out() samples each of *i, *q, valid until the next call
    void run(const int16_t *x, uint64_t tick, const float **i, const float **q);

    static constexpr int K0 = 56;                   // the first filter's tap pairs, at most

  private:
    struct Half {                                   // complex, 2:1
        std::vector<float> g;                       // one side's taps, from the middle
        std::vector<float> ie, io, qe, qo;          // history, then the block: even and odd samples
        size_t n = 0;                               // samples in: 2n
        std::vector<float> i, q;
    };
    void first_stage(const int16_t *x);
    void mix(uint64_t tick);
    static void half(Half &h, const float *i, const float *q);

    int d_ = 2, used0_ = K0;
    uint64_t delay_ = 0, inc_ = 0;                  // inc_: the oscillator's turn a tick, 2^64 = once round
    std::vector<float> g0_, e_, o_, i_, q_;
    std::vector<float> ri_, rq_;                    // the oscillator over ROT samples
    static constexpr size_t ROT = 256;
    std::vector<Half> halves_;
};
