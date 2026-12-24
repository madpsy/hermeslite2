// The FST4 and FST4W decoders (src/fst4.h, src/fst4w.h) for the page's worker (src/engine/decoders/fst4worker.ts),
// behind a plain C ABI: a decoder is a handle; a period's samples and text go in through buffers it owns; its decodes
// come out as text.
//
// Built from code derived from WSJT-X's (src/), GNU GPL v3, and so is this.
#include <cstdio>
#include <sstream>
#include <string>
#include <vector>

#include "fst4.h"
#include "fst4w.h"

namespace {

struct Handle {
    fst4::Decoder fst4;
    fst4w::Decoder fst4w;
    std::vector<float> samples;
    std::string text, out;

    // The samples at the decoders' 16-bit scale, a whole period of them. False: silence, which jt9 doesn't decode.
    bool ready(int period_s) {
        out.clear();
        samples.resize(static_cast<size_t>(period_s) * 12000);
        bool any = false;
        for (float& v : samples) {
            v *= 32768.0f;
            any |= v != 0.0f;
        }
        return any;
    }
    // snr|dt|freq|a priori type (0: none)|message|then WSJT-X's own figures for the decode (fst4_decodes.dat's), for the
    // tests: icand itry ijitter ntype keff nsync_qual nharderrors dmin nhp hd csync xsnr
    void line(const fst4w::Result& r) {
        std::string msg = r.msg;
        msg.erase(msg.find_last_not_of(' ') + 1);
        char b[320];
        std::snprintf(b, sizeof b, "%d|%.9g|%.9g|%d|%s|%d %d %d %d %d %d %d %.9g %d %.9g %.9g %.9g\n", r.nsnr, r.xdt, r.fsig,
                      r.nap, msg.c_str(), r.icand, r.itry, r.ijitter, r.ntype, r.keff, r.nsync_qual, r.nharderrors, r.dmin,
                      r.nhp, r.hd, r.csync, r.xsnr);
        out += b;
    }
};

}  // namespace

extern "C" {

Handle* fst4_new() { return new Handle; }
void fst4_free(Handle* h) { delete h; }

// Where to write a period's n samples (12 kHz, from its start, full scale 1), and n bytes of UTF-8: until the next call.
float* fst4_samples(Handle* h, int n) {
    h->samples.assign(static_cast<size_t>(n), 0.0f);
    return h->samples.data();
}
char* fst4_text(Handle* h, int n) {
    h->text.assign(static_cast<size_t>(n), '\0');
    return &h->text[0];
}
const char* fst4_out(Handle* h) { return h->out.c_str(); }

// The period written decoded as FST4 and let go: signals whose lowest tone is from lo to hi Hz, those near rx first;
// progress: how far the contact has got (0..5: Tx6 on, Tx1 .. Tx5), for what is tried with my call and the other
// station's, a line each at fst4_text (empty: none). How many bytes at fst4_out.
int fst4_decode(Handle* h, int period_s, int depth, int lo, int hi, int rx, int progress) {
    fst4::Options o;
    o.ntrperiod = period_s;
    o.ndepth = depth;
    o.nfa = lo;
    o.nfb = hi;
    o.nfqso = rx;
    o.nqsoprogress = progress;
    std::istringstream calls(h->text);
    std::getline(calls, o.mycall);
    std::getline(calls, o.hiscall);
    if (h->ready(period_s)) h->fst4.decode(h->samples.data(), 0, o, [h](const fst4::Result& r) { h->line(r); });
    h->samples = {};
    return static_cast<int>(h->out.size());
}

// The period written decoded as FST4W and let go: signals whose lowest tone is within tol (at most 100) of rx, Hz; my
// call at fst4_text.
int fst4w_decode(Handle* h, int period_s, int depth, int rx, int tol) {
    fst4w::Options o;
    o.ntrperiod = period_s;
    o.ndepth = depth;
    o.nfqso = rx;
    o.ntol = tol;
    o.mycall = h->text;
    o.hiscall = "";
    o.plotspec = false;
    o.spread = fst4w::Options::Spread::Off;
    if (h->ready(period_s)) h->fst4w.decode(h->samples.data(), 0, o, [h](const fst4w::Result& r) { h->line(r); }, nullptr);
    h->samples = {};
    return static_cast<int>(h->out.size());
}

// What FST4W's decoder keeps from period to period, for one in another worker to go on from: the stations heard ("call
// K1ABC FN42") and the hashed calls' table, a line each. How many bytes at fst4_out.
int fst4w_save(Handle* h) {
    h->out.clear();
    for (const std::string& c : h->fst4w.calls()) h->out += "call " + c + "\n";
    h->out += h->fst4w.save_hashes();
    return static_cast<int>(h->out.size());
}
// The same back, written at fst4_text; before the first decode. 0: not taken.
int fst4w_load(Handle* h) {
    std::vector<std::string> calls;
    std::string hashes;
    std::istringstream in(h->text);
    for (std::string l; std::getline(in, l);) {
        if (l.rfind("call ", 0) == 0) calls.push_back(l.substr(5));
        else hashes += l + "\n";
    }
    if (!h->fst4w.load_hashes(hashes)) return 0;
    h->fst4w.load_calls(calls);
    return 1;
}
}
