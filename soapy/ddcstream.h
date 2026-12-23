// The kiwi-offload gateware's receiver stream (gateware/README.md "Stream format"): KOD1 datagrams carrying KOW2
// frames of 16-word groups, checked and decoded to 16-bit I/Q.
//
// The radio sends UDP without checksums, so a datagram is checked completely before anything in it is used, and one
// that fails is dropped whole. A DDC's samples are held from one SYNC to the next (128 groups), so that groups lost on
// the way are replaced by exactly as many zeros: sample n of an epoch is always the n-th the DDC made after its marker.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include <complex>
#include <cstddef>
#include <cstdint>
#include <memory>

using cs16 = std::complex<int16_t>;

// A DDC's run of samples from a marker on.
struct Epoch {
    int epoch = 0;              // the gateware's count of the DDC's releases (8 bits)
    int r2 = 1;                 // the rate is 768 kHz / r2
    int bits = 16;
    uint64_t tick = 0;          // the ADC tick (48 bits) at the release
    // the ADC tick at which sample n was at the antenna. The filters hold a signal for 975 r2 + 53 ticks (measured on
    // the gateware's own code in a simulator, for every r2)
    uint64_t sample_tick(uint64_t n) const {
        return (tick + 100ull * uint64_t(r2) * n - (975ull * uint64_t(r2) + 53)) & 0xffffffffffffull;
    }
    uint32_t step() const { return 100u * uint32_t(r2); }   // ticks a sample
};

class DdcStream {
  public:
    static constexpr int MAX_DDC = 15;

    class Sink {
      public:
        virtual ~Sink() = default;
        // samples first.. of the DDC's epoch, 32768 = full scale
        virtual void iq(int ddc, const Epoch &ep, uint64_t first, const cs16 *s, size_t n) = 0;
        // the last complete 2^16-tick ADC window: it ended at tick window * 2^16; its status word (wire.h stat_*)
        virtual void adc_status(uint32_t window, uint32_t stat) = 0;
        // the DDC's samples can't be placed until its next marker (or the break was too long to fill): it has to be
        // released again
        virtual void desync(int ddc) = 0;
    };

    struct Stats {
        uint64_t datagrams = 0, lost = 0, corrupt = 0, groups_missing = 0, desyncs = 0;
    };

    explicit DdcStream(int nddc) : nddc_(nddc < MAX_DDC ? nddc : MAX_DDC) {}
    // one KOD1 datagram; false when it failed its checks (why() says what)
    bool datagram(const uint8_t *d, size_t len, Sink &sink);
    const Stats &stats() const { return stats_; }
    const char *why() const { return why_; }
    void reset();               // the stream starts again (the radio's counters with it)

  private:
    struct Ddc {
        bool live = false;
        Epoch ep;
        uint32_t groups = 0;    // since the marker
        uint64_t committed = 0; // samples given to the sink since the marker
        std::unique_ptr<cs16[]> stage;  // samples since the last SYNC
        size_t n = 0, cap = 0;
        cs16 *room(size_t more);        // where the next `more` samples go
        bool loss = false;
        size_t loss_at = 0;     // where in stage a loss happened: the zeros go there
    };
    const char *check(const uint8_t *d, size_t len) const;
    void lose();
    void marker(int tag, const uint32_t *g, Sink &sink);
    void sync(int tag, const uint32_t *g, Sink &sink);
    void drop(int tag, Sink &sink);

    const int nddc_;
    Ddc ddc_[MAX_DDC];
    bool have_seq_ = false, have_index_ = false;
    uint32_t last_seq_ = 0, next_index_ = 0, last_window_ = 0;
    Stats stats_;
    const char *why_ = "";
};

// one data group into out[]: S pairs of B-bit mantissas after the 8-bit header (MSB first, imaginary then real), times
// 2^e. Returns S (wire.h group_samples)
int decode_group(const uint32_t g[16], int bits, cs16 *out);
