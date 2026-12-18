// hl2relay: the wideband stream on standard output (see stdout.h).
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "stdout.h"
#include "util.h"

#include <fcntl.h>
#include <poll.h>
#include <unistd.h>
#include <algorithm>
#include <cerrno>
#include <chrono>
#include <cstring>

// ---------------------------------------------------------------------------------------------------- the timeline
BlockTimeline::Step BlockTimeline::place(uint64_t t48, uint64_t bs) {
    constexpr uint64_t M48 = (uint64_t(1) << 48) - 1;
    t48 &= M48;
    uint64_t tick;
    Step s = {NEXT, 0};
    if (!have_) {
        tick = t48;
        have_ = true;
        s.kind = FIRST;
    } else {
        const int64_t delta = int64_t((t48 - next_) << 16) >> 16;      // (48-bit wrap)
        tick = next_ + uint64_t(delta);
        if (delta < 0 && delta > -10 * rate_) return {STALE, 0};        // already filled
        if (delta != 0) {
            const bool plausible = delta > 0 && delta <= rate_ && uint64_t(delta) % bs == 0;
            if (!plausible) {
                // a damaged header, or the radio restarted: believe it only when the next block follows on from it
                if (have_cand_ && cand_next_ == t48) {
                    tick = t48;
                    s = {RESYNC, delta};
                } else {
                    have_cand_ = true;
                    cand_next_ = (t48 + bs) & M48;
                    return {BAD, 0};
                }
            } else {
                s = {GAP, delta};
            }
        }
    }
    have_cand_ = false;
    next_ = tick + bs;
    return s;
}

// ---------------------------------------------------------------------------------------------------- unpacking
template <int B>
static int unpack_b(int16_t *out, const uint8_t *p, int nw) {
    uint64_t acc = 0;                       // valid bits at the top
    int nb = 0, k = 0;
    for (int i = 0; i < nw; i++) {
        uint32_t w;
        std::memcpy(&w, p + 4 * i, 4);
        acc |= uint64_t(w) << (32 - nb);
        nb += 32;
        while (nb >= B) {
            const int32_t s = int32_t(int64_t(acc) >> (64 - B));
            acc <<= B;
            nb -= B;
            out[k++] = int16_t(s * (1 << (16 - B)));
        }
    }
    return k;
}

int unpack_s16(int16_t *out, const uint8_t *words, int nw, int bits) {
    switch (bits) {
    case 12: return unpack_b<12>(out, words, nw);
    case 11: return unpack_b<11>(out, words, nw);
    case 10: return unpack_b<10>(out, words, nw);
    case 8: return unpack_b<8>(out, words, nw);
    default: return 0;
    }
}

// ---------------------------------------------------------------------------------------------------- the sink
StdoutSink::StdoutSink(int fd, double rate_hz, size_t ring_bytes)
    : fd_(fd), rate_(rate_hz), cap_(ring_bytes), ring_(new uint8_t[ring_bytes]), tl_(rate_hz),
      tmp_(new int16_t[1024]) {}

StdoutSink::~StdoutSink() { stop(); }

bool StdoutSink::start(std::string &err) {
    if (isatty(fd_)) { err = "standard output is a terminal: send it to a program or a file"; return false; }
#ifdef F_SETPIPE_SZ
    fcntl(fd_, F_SETPIPE_SZ, 1 << 20);      // (a pipe: room for ~7 ms rather than ~0.4; refused quietly if not allowed)
#endif
    thr_ = std::thread(&StdoutSink::writer, this);
    return true;
}

void StdoutSink::stop() {
    if (!thr_.joinable()) return;
    stop_ = true;
    for (int i = 0; i < 100 && !done_; i++) std::this_thread::sleep_for(std::chrono::milliseconds(10));
    if (done_) thr_.join();
    else thr_.detach();                     // (blocked in write() on a reader that has stopped reading)
}

bool StdoutSink::put(const void *src, size_t n) {
    const uint64_t h = head_.load(std::memory_order_relaxed), t = tail_.load(std::memory_order_acquire);
    if (cap_ - (h - t) < n) return false;
    const size_t at = size_t(h % cap_), first = std::min(n, cap_ - at);
    std::memcpy(ring_.get() + at, src, first);
    std::memcpy(ring_.get(), static_cast<const uint8_t *>(src) + first, n - first);
    head_.store(h + n, std::memory_order_release);
    return true;
}

bool StdoutSink::put_zeros(size_t n) {
    const uint64_t h = head_.load(std::memory_order_relaxed), t = tail_.load(std::memory_order_acquire);
    if (cap_ - (h - t) < n) return false;
    const size_t at = size_t(h % cap_), first = std::min(n, cap_ - at);
    std::memset(ring_.get() + at, 0, first);
    std::memset(ring_.get(), 0, n - first);
    head_.store(h + n, std::memory_order_release);
    return true;
}

void StdoutSink::block(const uint8_t *words, int nw, int bits, uint64_t tick48) {
    const int bs = wb_block_samples(bits);
    const BlockTimeline::Step s = tl_.place(tick48, uint64_t(bs));
    switch (s.kind) {
    case BlockTimeline::STALE:
    case BlockTimeline::BAD: return;
    case BlockTimeline::GAP:
        owed_ += uint64_t(s.gap);
        lost_ += uint64_t(s.gap);
        gaps_++;
        if (!logged_gap_) {
            logged_gap_ = true;
            util::log("stdout: %lld samples (%.2f ms) lost on the way from the radio, sent as zeros (counted in the "
                      "status line from now on)", (long long) s.gap, s.gap / rate_ * 1e3);
        }
        break;
    case BlockTimeline::RESYNC:
        util::log("stdout: the radio's sample count jumped by %+lld samples (did it restart?): the stream goes on "
                  "from there", (long long) s.gap);
        restarts_++;
        break;
    default: break;
    }
    if (unpack_s16(tmp_.get(), words, nw, bits) != bs) return;     // (the caller checks the frame: not reached)
    if (owed_ > uint64_t(rate_)) {
        // the reader is more than a second behind (or the radio lost that much): don't make it up with zeros
        util::log("stdout: %.1f s of samples could not be sent: the stream's timing starts afresh", owed_ / rate_);
        owed_ = 0;
        restarts_++;
    }
    const size_t need = size_t(owed_ + uint64_t(bs)) * 2;
    if (cap_ - (head_.load(std::memory_order_relaxed) - tail_.load(std::memory_order_acquire)) < need) {
        owed_ += uint64_t(bs);
        overrun_ += uint64_t(bs);
        if (!logged_overrun_) {
            logged_overrun_ = true;
            util::log("stdout: the reader is not keeping up (%.0f MB/s needed): samples it had no room for are sent "
                      "as zeros later (counted in the status line from now on)", rate_ * 2 / 1e6);
        }
        return;
    }
    if (owed_) put_zeros(size_t(owed_) * 2);
    owed_ = 0;
    put(tmp_.get(), size_t(bs) * 2);
}

size_t StdoutSink::drain(uint8_t *out, size_t max) {
    const uint64_t t = tail_.load(std::memory_order_relaxed), h = head_.load(std::memory_order_acquire);
    const size_t n = size_t(std::min<uint64_t>(h - t, max));
    for (size_t i = 0; i < n; i++) out[i] = ring_[size_t((t + i) % cap_)];
    tail_.store(t + n, std::memory_order_release);
    return n;
}

void StdoutSink::writer() {
    while (!stop_) {
        const uint64_t t = tail_.load(std::memory_order_relaxed), h = head_.load(std::memory_order_acquire);
        if (h == t) {
            std::this_thread::sleep_for(std::chrono::microseconds(500));
            continue;
        }
        const size_t at = size_t(t % cap_);
        const size_t n = size_t(std::min<uint64_t>({h - t, cap_ - at, uint64_t(1) << 20}));
        const ssize_t k = ::write(fd_, ring_.get() + at, n);
        if (k > 0) {
            tail_.store(t + uint64_t(k), std::memory_order_release);
            written_ += uint64_t(k);
            continue;
        }
        if (k < 0 && errno == EINTR) continue;
        if (k < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {   // (a non-blocking descriptor, as inherited)
            pollfd p = {fd_, POLLOUT, 0};
            poll(&p, 1, 100);
            continue;
        }
        util::log("stdout: %s: the reader has gone", k < 0 ? strerror(errno) : "nothing written");
        closed_ = true;
        break;
    }
    done_ = true;
}
