// The JS8 receiver for the page (engine/decoders/js8worker.ts): the receiver project's decoder, stream and message
// assembly (src/, JS8Call's own code without Qt; see js8_decoder.h), a receiver's 12 kHz audio in, what's made of it
// out as JSON. Wired as that project's js8_live.cpp wires them, but for its worker thread (this module is in a worker
// already) and its clock (the audio's own UTC stamps).
//
//   hl2js8_prepare(set)               the submodes of `set` made (bits: Normal 1, Fast 2, Turbo 4, Slow 8, Ultra 16),
//                                     shared by every receiver; one not made isn't decoded
//   hl2js8_open() -> h, hl2js8_close(h)
//   hl2js8_listen(h, set)             the submodes this one decodes
//   hl2js8_station(h, call, grid, groups)   this station's, for what's to it (groups: spaces between)
//   hl2js8_in(h, n) -> int16*         where to put n samples
//   hl2js8_push(h, n, utc_ms, dial)   them, the first at utc_ms, the receiver on `dial` Hz (moved: it starts afresh)
//   hl2js8_take(h) -> const char*     what came since the last: see news() below
//   hl2js8_encode(submode, kind, frame) -> uint8*   a frame's 79 tones, for the checks of the transmitter's
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <map>
#include <memory>
#include <set>
#include <string>
#include <tuple>
#include <vector>

#include "js8_assembler.h"
#include "js8_decoder.h"
#include "js8_stream.h"

#ifdef HL2JS8_WISDOM
#include "js8_wisdom.h"
#else
static const char* const JS8_WISDOM = nullptr;
#endif

using namespace skimmer::js8;

namespace {

// The stamps and the samples' own count further apart than this: audio lost (silence put in for it) or too much.
constexpr int64_t DRIFT_MS = 50;
// More than this and it's another time altogether.
constexpr int64_t GAP_MS = 20'000;
// The receiver's audio: nothing above it.
constexpr int TOP_HZ = 3200;
constexpr int AGING_MIN = 10;

std::shared_ptr<Decoder> decoder;
int made = 0;

int bit_of(int submode) { return submode == Normal ? 1 : submode << 1; }

std::string trim(const std::string& s) {
    const size_t a = s.find_first_not_of(' ');
    return a == std::string::npos ? "" : s.substr(a, s.find_last_not_of(' ') - a + 1);
}

// A JSON string of the assembly's text (UTF-8; its end mark left out: "end" says it).
std::string str(const std::string& latin) {
    std::string bare;
    for (const char c : latin)
        if (c != asmtext::EOT) bare += c;
    std::string out = "\"";
    for (const char c : asmtext::to_utf8(trim(bare))) {
        const auto u = static_cast<unsigned char>(c);
        if (c == '"' || c == '\\') (out += '\\') += c;
        else if (u < 32 || u == 127) {
            char b[8];
            std::snprintf(b, sizeof b, "\\u%04x", u);
            out += b;
        } else out += c;
    }
    return out + '"';
}

std::string num(double v) {
    char b[32];
    std::snprintf(b, sizeof b, "%.3f", std::isfinite(v) ? v : 0.0);
    return b;
}
std::string num(int64_t v) { return std::to_string(v); }
const char* yes(bool b) { return b ? "true" : "false"; }

class Rx : public Assembler::Listener {
public:
    void listen(int set) {
        const bool ultra = (set & 16) != 0;
        if (stream_ && ultra != ultra_) stream_.reset();
        set_ = set;
        ultra_ = ultra;
    }

    void station(const std::string& call, const std::string& grid, const std::string& groups) {
        call_ = call;
        grid_ = grid;
        groups_.clear();
        for (size_t a = 0; a < groups.size();) {
            const size_t b = std::min(groups.find(' ', a), groups.size());
            if (b > a) groups_.push_back(groups.substr(a, b - a));
            a = b + 1;
        }
        // (the assembly has its station from the start: what's been heard goes on in the page)
        forget();
    }

    int16_t* in(int n) {
        in_.resize(static_cast<size_t>(std::max(n, 0)));
        return in_.data();
    }

    void push(size_t n, int64_t utc, int dial) {
        n = std::min(n, in_.size());
        if (!decoder || !n) return;
        if (dial != dial_) {
            dial_ = dial;
            stream_.reset();
            forget();
        }
        if (stream_) {
            const int64_t late = utc - stream_->stream_ms();
            if (late < -GAP_MS || late > GAP_MS) stream_.reset();
            else if (late > DRIFT_MS) {
                const std::vector<int16_t> none(static_cast<size_t>(late) * RX_SAMPLE_RATE / 1000, 0);
                stream_->push(none.data(), none.size());
            } else if (late < -DRIFT_MS) {
                const size_t extra = std::min(n, static_cast<size_t>(-late) * RX_SAMPLE_RATE / 1000);
                in_.erase(in_.begin(), in_.begin() + static_cast<std::ptrdiff_t>(extra));
                n -= extra;
            }
        }
        if (!stream_) start(utc);
        if (!asm_) assemble(utc);
        stream_->push(in_.data(), n);
        const int64_t t = stream_->stream_ms();
        while (!cycles_.empty() && cycles_.begin()->first.first < t - 600'000) cycles_.erase(cycles_.begin());
        while (!heard_.empty() && std::get<0>(*heard_.begin()) < t - 120'000) heard_.erase(heard_.begin());
        // (it keeps all it has heard: afresh each UTC day)
        if (t / 86'400'000 != day_) assemble(t);
        asm_->tick(t);
    }

    // {"frames":[...],"messages":[...],"rows":[...],"gone":[Hz...],"calls":[...],"spots":[...],"runs":[submode bits]}
    const char* take() {
        out_ = "{\"frames\":[" + frames_ + "],\"messages\":[" + messages_ + "],\"rows\":[";
        std::string gone;
        bool any = false;
        for (const auto& [offset, row] : rows_) {
            if (row.empty()) gone += (gone.empty() ? "" : ",") + num(int64_t{offset});
            else {
                out_ += (any ? "," : "") + row;
                any = true;
            }
        }
        out_ += "],\"gone\":[" + gone + "],\"calls\":[" + calls_ + "],\"spots\":[" + spots_ + "],\"runs\":[" + runs_ + "]}";
        frames_.clear(), messages_.clear(), rows_.clear(), calls_.clear(), spots_.clear(), runs_.clear();
        return out_.c_str();
    }

private:
    static void add(std::string& list, const std::string& item) { list += (list.empty() ? "" : ",") + item; }

    void start(int64_t utc) {
        StreamConfig cfg;
        cfg.nfa = 0;
        cfg.nfb = TOP_HZ;
        cfg.startupHold = false;
        cfg.ultra = ultra_;
        stream_ = std::make_unique<Stream>(cfg, decoder);
        stream_->on_run = [this](const Stream::Run& r) {
            run_ = r.params;
            asm_->decode_started(r.now_ms);
        };
        stream_->on_decode = [this](const Stream::Decode& d) {
            const auto& e = d.event;
            // (a submode another receiver has made, not listened to here)
            if (!(set_ & bit_of(e.mode))) return;
            // its period's start: where its window starts in the minute, the last such moment before the decode
            const int k = e.mode == Normal ? run_.kposA : e.mode == Fast ? run_.kposB : e.mode == Turbo ? run_.kposC : e.mode == Slow ? run_.kposE : run_.kposI;
            const int64_t at = int64_t{k} * 1000 / RX_SAMPLE_RATE;
            const int64_t cycle = d.now_ms - ((d.now_ms % 60'000 - at) + 60'000) % 60'000;
            cycles_[{d.now_ms, e.mode}] = cycle;
            // The same frame of the same period decoded again: JS8Call drops it only within half a period, and its Turbo
            // runs come 3.1 s apart, so it takes most Turbo frames twice, their words twice in the line and any
            // checksum wrong. Once is enough here.
            const auto same = std::tie(cycle, e.mode, e.type, e.data);
            for (const auto& [at_, mode, type, data, hz] : heard_)
                if (std::tie(at_, mode, type, data) == same && std::abs(hz - e.frequency) < 16) return;
            heard_.emplace(cycle, e.mode, e.type, e.data, e.frequency);
            asm_->decoded(e, d.now_ms);
            if (!d.accepted) return;
            const DecodedText& t = d.text;
            const auto to = t.directedMessage();
            add(frames_, "{\"utc\":" + num(cycle) + ",\"submode\":" + num(int64_t{e.mode}) + ",\"snr\":" + num(int64_t{e.snr}) + ",\"dt\":" + num(double{e.xdt}) +
                             ",\"freq\":" + num(double{e.frequency}) + ",\"kind\":" + num(int64_t{e.type}) + ",\"quality\":" + num(double{e.quality}) + ",\"unsure\":" + yes(t.isLowConfidence()) +
                             ",\"frame\":" + str(e.data) + ",\"from\":" + str(!to.empty() ? to[0] : t.compoundCall()) + ",\"to\":" + str(to.size() > 1 ? to[1] : "") +
                             ",\"text\":" + str(t.message()) + "}");
        };
        stream_->on_event = [this](const event::Variant& v, int64_t now) {
            if (!std::holds_alternative<event::DecodeFinished>(v)) return;
            asm_->decode_done(now);
            add(runs_, num(int64_t{run_.nsubmodes}));
        };
        stream_->start(utc);
    }

    // The assembly over, every row it showed gone.
    void forget() {
        if (asm_)
            for (const auto& [offset, row] : asm_->band_rows()) rows_[offset].clear();
        asm_.reset();
    }

    void assemble(int64_t now) {
        AssemblerConfig cfg;
        cfg.my_callsign = call_;
        cfg.my_grid = grid_;
        cfg.my_groups = groups_;
        cfg.dial = dial_;
        // (nothing of the last dial is in it: its spots needn't wait)
        cfg.band_changed_ms = (now - 60'000) / 1000 * 1000;
        cfg.activity_aging = AGING_MIN;
        forget();
        asm_ = std::make_unique<Assembler>(cfg, this);
        day_ = now / 86'400'000;
    }

    int64_t cycle(int64_t utc, int submode) const {
        const auto it = cycles_.find({utc, submode});
        return it != cycles_.end() ? it->second : utc;
    }

    // One message, whole: `sum` whether its checksum agreed.
    void message(const Assembler::CommandDetail& c, int64_t now, const std::string& text, bool to_me, bool sum) {
        const int64_t utc = c.utcTimestamp == NO_TIME ? now : c.utcTimestamp;
        add(messages_, "{\"utc\":" + num(cycle(utc, c.submode)) + ",\"heard\":" + num(utc) + ",\"submode\":" + num(int64_t{c.submode}) + ",\"snr\":" + num(int64_t{c.snr}) +
                           ",\"freq\":" + num(int64_t{c.offset}) + ",\"from\":" + str(c.from) + ",\"to\":" + str(c.to) + ",\"cmd\":" + str(c.cmd) + ",\"num\":" + str(c.extra) +
                           ",\"grid\":" + str(c.grid) + ",\"text\":" + str(text) + ",\"relay\":" + str(c.relayPath) + ",\"toMe\":" + yes(to_me) + ",\"sum\":" + yes(sum) + "}");
    }

    void directed(const Assembler::Directed& d) override { message(d.cmd, d.now, d.cmd.text, d.toMe, true); }
    void buffer(const Assembler::Buffer& b) override {
        // (one whose checksum doesn't agree goes no further in the assembly: the page says so)
        if (b.kind != Assembler::Buffer::Complete || b.valid) return;
        const auto& bufs = asm_->message_buffers();
        const auto it = bufs.find(b.offset);
        if (it != bufs.end()) message(it->second.cmd, b.now, b.message, b.to == call_, false);
    }
    void band(const Assembler::Band& b) override {
        const auto& r = b.row;
        rows_[r.offset] = "{\"freq\":" + num(int64_t{r.offset}) + ",\"utc\":" + num(r.last) + ",\"snr\":" + str(r.snr) + ",\"speed\":" + str(r.sub) + ",\"cq\":" + yes(r.cq) +
                          ",\"toMe\":" + yes(r.mycall) + ",\"end\":" + yes(r.text.find(asmtext::EOT) != std::string::npos && r.text.find_last_not_of(' ') == r.text.rfind(asmtext::EOT)) +
                          ",\"text\":" + str(r.text) + "}";
    }
    void bandGone(const Assembler::BandGone& g) override { rows_[g.offset].clear(); }
    void call(const Assembler::Call& c) override {
        const auto& d = c.cd;
        // (a relay's path names calls that weren't heard here)
        if (!d.through.empty() || d.snr <= -60) return;
        const int64_t utc = d.utcTimestamp == NO_TIME ? c.now : d.utcTimestamp;
        add(calls_, "{\"call\":" + str(d.call) + ",\"utc\":" + num(utc) + ",\"submode\":" + num(int64_t{d.submode}) + ",\"snr\":" + num(int64_t{d.snr}) + ",\"freq\":" + num(int64_t{d.offset}) +
                        ",\"grid\":" + str(d.grid) + ",\"cq\":" + num(d.cqTimestamp == NO_TIME ? int64_t{0} : d.cqTimestamp) + "}");
    }
    void spot(const Assembler::Spot& s) override {
        const auto& d = s.cd;
        if (!s.pskreporter || !d.through.empty() || d.snr <= -60) return;
        const int64_t utc = d.utcTimestamp == NO_TIME ? s.now : d.utcTimestamp;
        add(spots_, "{\"call\":" + str(d.call) + ",\"utc\":" + num(cycle(utc, d.submode)) + ",\"submode\":" + num(int64_t{d.submode}) + ",\"snr\":" + num(int64_t{d.snr}) +
                        ",\"freq\":" + num(int64_t{d.offset}) + ",\"grid\":" + str(d.grid) + "}");
    }

    int set_ = 15;
    bool ultra_ = false;
    int dial_ = 0;
    std::string call_, grid_;
    std::vector<std::string> groups_;
    std::unique_ptr<Assembler> asm_;
    std::unique_ptr<Stream> stream_;
    DecParams run_{};
    int64_t day_ = -1;
    std::vector<int16_t> in_;
    // each frame's period, by when it was decoded and its submode
    std::map<std::pair<int64_t, int>, int64_t> cycles_;
    // the frames of the last two minutes: period, submode, type, frame, Hz
    std::set<std::tuple<int64_t, int, int, std::string, float>> heard_;
    std::string frames_, messages_, calls_, spots_, runs_, out_;
    std::map<int, std::string> rows_;  // empty: gone
};

}  // namespace

extern "C" {

int hl2js8_prepare(int set) {
    try {
        if (!decoder) decoder = std::make_shared<Decoder>(0, JS8_WISDOM);
        if (set & ~made) decoder->make(set, JS8_WISDOM);
        made |= set;
        return 0;
    } catch (...) {
        return -1;
    }
}
Rx* hl2js8_open() { return new Rx; }
void hl2js8_close(Rx* h) { delete h; }
void hl2js8_listen(Rx* h, int set) { h->listen(set); }
void hl2js8_station(Rx* h, const char* call, const char* grid, const char* groups) { h->station(call, grid, groups); }
int16_t* hl2js8_in(Rx* h, int n) { return h->in(n); }
void hl2js8_push(Rx* h, int n, double utc_ms, int dial) { h->push(static_cast<size_t>(std::max(n, 0)), static_cast<int64_t>(std::floor(utc_ms)), dial); }
const char* hl2js8_take(Rx* h) { return h->take(); }

const uint8_t* hl2js8_encode(int submode, int kind, const char* frame) {
    static uint8_t tones[NUM_SYMBOLS];
    int t[NUM_SYMBOLS];
    try {
        encode(kind, costas::array(submode::costas(submode)), frame, t);
    } catch (...) {
        return nullptr;
    }
    std::copy_n(t, NUM_SYMBOLS, tones);
    return tones;
}

}  // extern "C"
