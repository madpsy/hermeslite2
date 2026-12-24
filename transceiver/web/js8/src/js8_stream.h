// JS8 (JS8Call 2.3.x) receive stream: 12 kHz audio in, Decoded frames out,
// as JS8Call itself turns its audio into decodes: the parts of
// JS8Call between the sound card and the decoder (js8_decoder.h): the
// Detector's d2, a minute of 12 kHz samples written in blocks of 3096 at the
// sample-in-minute (Detector.cpp), and MainWindow's scheduler (dataSink,
// decode, decodeEnqueueReadyExperiment, decodeProcessQueue, decodeStart,
// decodeDone; mainwindow.cpp), which every block decides which submodes'
// cycles are ready (Normal, Fast, Turbo and Slow at once: the multi-decoder)
// and starts a decoder run over them, at most one run a second; and the
// dedupe of processDecodeEvent, which drops a frame decoded again within
// half its submode's period.
//
// Kept exactly, quirks included (each is the reference's behaviour): the
// last 144 ms of each minute are never written to d2, and the rest of the
// previous minute is zeroed at the first block after the minute; a run's
// nutc is the cycle label of its lowest submode two seconds back, so often
// the previous cycle's, and one label for every submode of the run;
// decodes are enqueued every block even while a run is held or busy, and
// several entries of a submode collapse to the last; the first 1.5 s of
// every cycle is decoded too (mostly zeros); no run starts before 11 s into
// the 15 s cycle monitoring started in (JS8Call's start-up hold: 2 s past
// half a Normal period before the next cycle's second 1); a frame decoded
// early in its cycle can be accepted twice.
// JS8Call's clock is the wall clock; here it is the stream's: every sample
// has a UTC (the first one's, given to push(), plus its count at 12 kHz),
// and the time the reference would read is the time of the chunk's first
// sample in the Detector and the time just after its last one in the
// scheduler (JS8Call's audio thread and GUI thread), which a clock function
// may move (a latency, or the wall clock). The Detector's is an idealised,
// zero-buffering model of the reference's "assuming no latency" (as
// js8ref-decode models it, so the two agree byte for byte): it puts d2[i] at
// the minute + i/12000 s, the right xdt for audio whose UTC is right. A live
// JS8Call can only read its clock once a buffer's last frame is in, at least
// a buffer (25 ms) plus its audio backend's latency later, so its xdt runs
// that much higher and decodes near a cycle's edges can differ; no replay
// can be exact there, the reference's own timing being the machine's. Audio
// is taken in chunks of 300 samples, as JS8Call's sound card delivers it
// (1200 frames at 48 kHz), counted from the first sample: push() keeps what
// does not fill one. The chunk size moves the scheduler's times (a run's by
// up to a chunk) but not what is decoded.
// The settings are JS8Call's defaults, but for the waterfall filter, off
// (the whole 0-5000 Hz searched): nfqso 1500, multi-decoder on, Normal
// selected, auto sync and drift off; js8-decode (js8_decode.cpp) shows the
// result is js8ref-decode's (the reference's own decoder, d2 and scheduler),
// byte for byte.
//
// Decodes run on the caller's thread (Runner::Synchronous: a decode takes
// no stream time, as js8ref-decode models it) or on a worker thread of the
// stream's own (Runner::Thread: JS8Call's Worker), which is handed a copy of
// d2 and the parameters when a run starts, while the stream goes on; its
// events are handled on the caller's thread by push() and pump(), at the
// time they are handled, and the stream is busy (no run starts, the queue
// grows) until its DecodeFinished is. Synchronous runs stamp every frame
// with the run's start, for the dedupe too; JS8Call stamps each as its GUI
// thread handles it, later for frames found later in the run (Turbo's come
// after any Slow pass). So the timing-sensitive cases are fixed one way
// here, as in js8ref-decode, and may go the other live: a Turbo frame
// decoded again 3.1 s later, accepted twice here, is 100 ms past the 3 s
// boundary; the 1 s gate between runs has 32 ms to spare.
//
// Contains JS8Call code (GPLv3; mainwindow.cpp and
// Detector.cpp (C) 2018 Jordan Sherer <kn4crd@gmail.com>, after WSJT-X).
#pragma once

#include <atomic>
#include <condition_variable>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#include "js8_decoder.h"
#include "js8_text.h"

namespace skimmer::js8 {

struct StreamConfig {
    int nfqso = 1500;        // freq(): the selected offset, decoded first
    int nfa = 0;             // decode range: the waterfall filter's, or 0..5000 with it off
    int nfb = 5000;
    bool syncStats = false;  // SyncStart/SyncState events (JS8Call's "decode attempts")
    bool multi = true;       // the multi-decoder: every submode, not just the selected one
    int submode = Normal;    // the selected submode (m_nSubMode): its period is m_TRperiod
    bool startupHold = true; // the start-up hold (2 s, 4 s with Slow selected, past its point)
    // HL2TRX: Ultra scheduled with the others (JS8Call's JS8_ENABLE_JS8I, on since its version 3, "JS8 60"). Off, the
    // schedule is 2.3's to the block.
    bool ultra = false;
    std::size_t chunk = 300; // samples a Detector::writeData (JS8Call: 1200 frames at 48 kHz)
    // "Now" when the reference would read the clock, from the stream time
    // (UTC ms of the sample there) it happens at; empty: the stream time.
    std::function<int64_t(int64_t stream_ms)> clock;
};

// A UTC time in ms as JS8Call's logs and the oracle print it, QDateTime's
// "yyyy-MM-ddTHH:mm:ss.zzz".
std::string format_utc(int64_t ms);

class Stream {
public:
    enum class Runner { Synchronous, Thread };

    // A decoder run starting (decodeStart): its time and dec_data.params.
    struct Run {
        int64_t now_ms;
        DecParams params;
    };
    // A Decoded event through the dedupe: accepted, or dropped as a repeat.
    struct Decode {
        const event::Decoded& event;
        const DecodedText& text;
        bool accepted;
        int64_t now_ms;
    };

    // Set before the first push(). on_event has every event but Decoded,
    // which goes to on_decode; on_note the reference's diagnostics (the
    // Detector's buffer moves and drops, the start-up hold point).
    std::function<void(const Run&)> on_run;
    std::function<void(const event::Variant&, int64_t now_ms)> on_event;
    std::function<void(const Decode&)> on_decode;
    std::function<void(const std::string&)> on_note;

    // decoder: may be shared by streams (its decode() calls are serialised,
    // so streams on worker threads wait for each other's runs); made here if
    // null: 4 to 8 s of CPU and about 54 MB, holding the FFTW planner lock (see
    // js8_decoder.h: make Decoders at start-up).
    explicit Stream(StreamConfig config = {}, std::shared_ptr<Decoder> decoder = nullptr,
                    Runner runner = Runner::Synchronous);
    ~Stream();
    Stream(const Stream&) = delete;
    Stream& operator=(const Stream&) = delete;

    // Monitoring starts (the Detector made, the start-up hold set) at the
    // UTC ms given; push() starts it at its first sample's if not called.
    void start(int64_t utc_ms);
    // Samples, the first at utc_ms; one whose UTC is more than 1 ms from the
    // next sample's (the first's + floor(samples * 1000 / 12000)) starts the
    // count again from it, after flush()ing a short chunk: the d2 position
    // goes on as the reference's does over a gap in its audio. Within 1 ms
    // (a caller rounding its stamps) the stream's own count goes on. Pass a
    // UTC only at the start and after a real gap, or use push(x, n). Whole
    // chunks only: the rest waits for the next push(), or flush().
    void push(const int16_t* x, std::size_t n, int64_t utc_ms);
    void push(const int16_t* x, std::size_t n);  // following on
    // The samples waiting for a whole chunk, as a last short chunk.
    void flush();
    // Runner::Thread: handle the worker's events so far, now; wait until it
    // has none to come (then pump() to handle them).
    void pump();
    void wait_idle();

    // The time of the stream: just after the last sample pushed.
    int64_t stream_ms() const { return time_of(samples_); }
    const int16_t* d2() const { return d2_.data(); }
    bool busy() const { return decoderBusy_; }
    // Runner::Thread: the worker's CPU seconds so far (its thread is named
    // "js8 decoder").
    double worker_cpu_s() const { return workerCpuS_.load(std::memory_order_relaxed); }

private:
    struct DecodeParams {
        int submode;
        int start;
        int sz;
    };

    int64_t time_of(int64_t samples) const { return anchor_ms_ + samples * 1000 / RX_SAMPLE_RATE; }
    int64_t clock(int64_t stream_ms) const { return config_.clock ? config_.clock(stream_ms) : stream_ms; }
    void note(const std::string& s) const {
        if (on_note) on_note(s);
    }
    void chunk(const int16_t* x, std::size_t n);

    // Detector
    void detectorClear();
    void resetBufferPosition();
    void resetBufferContent();
    unsigned secondInPeriod() const;
    std::vector<int> writeData(const int16_t* data, std::size_t frames);

    // MainWindow
    void dataSink(int64_t frames);
    bool decode(int k);
    bool decodeEnqueueReadyExperiment(int k, int k0);
    bool decodeProcessQueue(int* pSubmode);
    void decodeStart();
    void decodeBusy(bool b);
    void decodeDone();
    int64_t nextTransmitCycle() const;
    bool isInDecodeDelayThreshold(int ms) const;
    void processDecodeEvent(const event::Variant& e);

    void worker();

    StreamConfig config_;
    std::shared_ptr<Decoder> decoder_;
    Runner runner_;
    int TRperiod_;

    // The stream's clock: anchor_ms_ is sample 0's UTC, samples_ the count
    // since, pending_ what waits for a whole chunk; now_ what the reference
    // would read.
    bool started_ = false;
    int64_t anchor_ms_ = 0;
    int64_t samples_ = 0;
    std::vector<int16_t> pending_;  // a chunk's room; pendingN_ of it used
    std::size_t pendingN_ = 0;
    int64_t now_ = 0;

    // dec_data
    std::vector<int16_t> d2_;
    DecParams params_;

    // Detector (NDOWN 1: 12 kHz in)
    static constexpr std::size_t MaxBufferSize = 7 * 512;
    std::vector<int16_t> buffer_;
    std::size_t bufferPos_ = 0;
    std::size_t samplesPerFFT_ = MaxBufferSize;
    int ns_ = 999;

    // MainWindow
    int ihsym_ = 0;
    int sinkK0_ = 999999999;  // dataSink's statics
    int sinkJa_ = 0;
    int decodeK0_ = 9999999;  // decode()'s
    bool decoderBusy_ = false;
    std::optional<int64_t> decoderBusyStartTime_;
    std::optional<int64_t> lastTxStopTime_;
    std::vector<DecodeParams> decoderQueue_;
    std::map<int, int> lastDecodeStartMap_;
    // FrameCacheKey (submode, frame) -> when accepted. Only found, inserted
    // and erased, so any map does (the reference's is unordered).
    std::map<std::pair<int, std::string>, int64_t> messageDupeCache_;

    // Runner::Thread
    std::thread thread_;
    std::mutex mu_;
    std::condition_variable cv_;
    bool quit_ = false;
    bool job_ = false;      // a run handed to the worker, not finished
    std::vector<int16_t> jobD2_;
    DecParams jobParams_;
    std::vector<event::Variant> events_;  // the worker's, not yet handled
    std::atomic<double> workerCpuS_{0.0};
};

}  // namespace skimmer::js8
