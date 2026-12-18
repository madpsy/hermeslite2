// hl2relay: the radio's wideband stream on standard output (--stdout): the ADC's own samples, 76.8 MS/s real,
// 0..38.4 MHz, as signed 16-bit little-endian values, one per sample, no header. Lost blocks are filled with zeros,
// so every sample keeps its place in time.
//
//   receive thread -> StdoutSink::block() -> ring (~0.87 s) -> writer thread -> fd 1
//
// The receive thread never waits for the reader: when the ring is full, a block's samples are owed and go out as
// zeros once there is room; a reader more than a second behind starts the stream's timing afresh.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <string>
#include <thread>

// Where each wideband block goes, from the ADC tick of its first sample (48 bits, wrapping): next in line, after a
// gap (samples lost: the radio's buffer was full or a datagram was lost or dropped), from the past (duplicated or
// reordered), or not believable (a damaged header) until the next block follows on from it (the radio restarted).
class BlockTimeline {
  public:
    enum Kind { FIRST, NEXT, GAP, STALE, BAD, RESYNC };
    struct Step {
        Kind kind;
        int64_t gap;                        // GAP: the samples missing before this block; RESYNC: the jump
    };
    explicit BlockTimeline(double rate_hz) : rate_(int64_t(rate_hz)) {}
    Step place(uint64_t tick48, uint64_t block_samples);
    void reset() { have_ = have_cand_ = false; }

  private:
    int64_t rate_;
    bool have_ = false, have_cand_ = false;
    uint64_t next_ = 0, cand_next_ = 0;
};

// one block's B-bit samples (MSB first within little-endian 32-bit words) as int16, the ADC's full scale at 16 bits;
// returns the samples written (32 nw / B)
int unpack_s16(int16_t *out, const uint8_t *words, int nw, int bits);

// samples per wideband block, and the block's words, by bits per sample (8, 10, 11, 12)
inline int wb_block_samples(int bits) { return bits == 12 ? 896 : 1024; }
inline int wb_block_words(int bits) { return wb_block_samples(bits) * bits / 32; }

class StdoutSink {
  public:
    StdoutSink(int fd, double rate_hz, size_t ring_bytes = size_t(1) << 27);
    ~StdoutSink();
    bool start(std::string &err);
    void stop();                            // waits up to 1 s for the writer (a stalled reader can hold it)

    // (receive thread) one wideband block: the frame's words, bits per sample, the tick of its first sample
    void block(const uint8_t *words, int nw, int bits, uint64_t tick48);

    bool closed() const { return closed_; }     // the reader went away
    uint64_t bytes_written() const { return written_; }
    uint64_t samples_lost() const { return lost_; }         // zeros for samples that never arrived
    uint64_t samples_overrun() const { return overrun_; }   // zeros for samples the reader had no room for
    uint64_t gaps() const { return gaps_; }
    uint64_t restarts() const { return restarts_; }         // the stream's timing started afresh

    // for tests: the ring's contents, as the writer would send them
    size_t drain(uint8_t *out, size_t max);

  private:
    bool put(const void *src, size_t n);    // all or nothing
    bool put_zeros(size_t n);
    void writer();

    int fd_;
    double rate_;
    size_t cap_;
    std::unique_ptr<uint8_t[]> ring_;
    std::atomic<uint64_t> head_{0}, tail_{0};
    BlockTimeline tl_;
    uint64_t owed_ = 0;                     // samples to send as zeros before the next block
    std::unique_ptr<int16_t[]> tmp_;
    std::thread thr_;
    std::atomic<bool> stop_{false}, closed_{false}, done_{false};
    std::atomic<uint64_t> written_{0}, lost_{0}, overrun_{0}, gaps_{0}, restarts_{0};
    bool logged_gap_ = false, logged_overrun_ = false;
};
