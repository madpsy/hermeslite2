// hl2relay: logging and clocks.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include <cstdarg>
#include <cstdio>
#include <ctime>
#include <mutex>
#include <string>

namespace util {

inline double mono() {
    timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec * 1e-9;
}
inline double utc() {
    timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    return t.tv_sec + t.tv_nsec * 1e-9;
}

extern int verbose;
// where messages go instead of stderr, when set (the SoapySDR driver: SoapySDR's log); level 0 log, 1 debug
extern void (*log_sink)(int level, const char *msg);
void vlog(int level, const char *fmt, va_list ap);
__attribute__((format(printf, 1, 2))) inline void log(const char *fmt, ...) {
    va_list ap; va_start(ap, fmt); vlog(0, fmt, ap); va_end(ap);
}
__attribute__((format(printf, 1, 2))) inline void debug(const char *fmt, ...) {
    va_list ap; va_start(ap, fmt); vlog(1, fmt, ap); va_end(ap);
}
__attribute__((format(printf, 1, 2))) std::string fmt(const char *f, ...);

// JSON string escaping
std::string json_str(const std::string &s);

}  // namespace util
