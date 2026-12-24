// HL2TRX: what js8_decoder.cpp takes of the receiver project's fft.h: the lock its FFTW plans are made under (a worker
// has one thread: nothing waits for it).
#pragma once

#include <mutex>

namespace skimmer {

inline std::mutex& fft_planner_lock() {
    static std::mutex m;
    return m;
}

}  // namespace skimmer
