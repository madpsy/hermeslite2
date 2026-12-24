// HL2TRX: what js8_stream.cpp takes of the receiver project's sysinfo.h, for its worker thread (Runner::Thread), which
// isn't used here: the module runs in a worker of its own.
#pragma once

#include <string>

namespace skimmer {

inline void name_thread(const std::string&) {}
inline double thread_cpu_s() { return 0; }

}  // namespace skimmer
