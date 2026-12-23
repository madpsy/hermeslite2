// hl2relay: logging and clocks.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "util.h"

namespace util {

int verbose = 0;
void (*log_sink)(int level, const char *msg) = nullptr;
static std::mutex log_mu;

void vlog(int level, const char *f, va_list ap) {
    if (log_sink) {
        char m[1024];
        vsnprintf(m, sizeof m, f, ap);
        log_sink(level, m);
        return;
    }
    if (level > verbose) return;
    timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    tm g;
    gmtime_r(&t.tv_sec, &g);
    char ts[64];
    snprintf(ts, sizeof ts, "%04d-%02d-%02d %02d:%02d:%02d.%03dZ", g.tm_year + 1900, g.tm_mon + 1, g.tm_mday, g.tm_hour,
             g.tm_min, g.tm_sec, int(t.tv_nsec / 1000000));
    char msg[1024];
    vsnprintf(msg, sizeof msg, f, ap);
    std::lock_guard<std::mutex> l(log_mu);
    fprintf(stderr, "%s %s\n", ts, msg);
    fflush(stderr);
}

std::string fmt(const char *f, ...) {
    va_list ap, ap2;
    va_start(ap, f);
    va_copy(ap2, ap);
    char b[512];
    int n = vsnprintf(b, sizeof b, f, ap);
    va_end(ap);
    if (n < int(sizeof b)) { va_end(ap2); return n < 0 ? std::string() : std::string(b, size_t(n)); }
    std::string s(size_t(n) + 1, '\0');
    vsnprintf(&s[0], s.size(), f, ap2);
    va_end(ap2);
    s.resize(size_t(n));
    return s;
}

std::string json_str(const std::string &s) {
    std::string o;
    for (unsigned char c : s) {
        if (c == '"' || c == '\\') { o += '\\'; o += char(c); }
        else if (c < 0x20) o += fmt("\\u%04x", c);
        else o += char(c);
    }
    return o;
}

}  // namespace util
