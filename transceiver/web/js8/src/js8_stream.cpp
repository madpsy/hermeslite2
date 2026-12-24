// JS8Call's Detector (Detector.cpp) and the receive scheduler of its
// MainWindow (mainwindow.cpp), as js8_stream.h describes. The functions keep
// the reference's names, order and arithmetic; what differs is marked SKIMMER:
// the clock (the stream's, see clock()), the GUI state (StreamConfig), the
// 48 kHz -> 12 kHz FIR (left out: the input is 12 kHz, each sample stored
// where the FIR's output would be), the waterfall, signal meter and auto-sync
// code of dataSink and decode (display only, or unreachable with auto sync
// off), and the decoder's thread (Runner).
#include "js8_stream.h"

#include "sysinfo.h"

#include <algorithm>
#include <cstdlib>
#include <cstdio>
#include <iterator>

namespace skimmer::js8 {

namespace {

constexpr int NMAX = NTMAX * 12000;  // d2's size, 720000

// mainwindow.cpp's roundUp(): the next multiple above, even from one.
int roundUp(int numToRound, int multiple) {
    if (multiple == 0) {
        return numToRound;
    }

    int roundDown = (numToRound / multiple) * multiple;
    return roundDown + multiple;
}

int64_t floor_div(int64_t a, int64_t b) { return a / b - ((a % b != 0) && ((a < 0) != (b < 0))); }

// commons.h
int code_time(int hour, int minute, int second) { return hour * 10000 + minute * 100 + second; }

// QDateTime::msecsTo and secsTo (truncated toward zero, as Qt's).
int64_t msecsTo(int64_t from, int64_t to) { return to - from; }
int64_t secsTo(int64_t from, int64_t to) { return (to - from) / 1000; }

}  // namespace

std::string format_utc(int64_t ms) {
    const int64_t s = floor_div(ms, 1000);
    const int64_t days = floor_div(s, 86400);
    const int sod = static_cast<int>(s - days * 86400);
    // Howard Hinnant's civil_from_days.
    const int64_t z = days + 719468;
    const int64_t era = floor_div(z, 146097);
    const int64_t doe = z - era * 146097;
    const int64_t yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    const int64_t doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    const int64_t mp = (5 * doy + 2) / 153;
    const int d = static_cast<int>(doy - (153 * mp + 2) / 5 + 1);
    const int m = static_cast<int>(mp < 10 ? mp + 3 : mp - 9);
    const int64_t y = yoe + era * 400 + (m <= 2);
    char b[48];
    std::snprintf(b, sizeof b, "%04lld-%02d-%02dT%02d:%02d:%02d.%03d", static_cast<long long>(y), m, d, sod / 3600,
                  sod / 60 % 60, sod % 60, static_cast<int>(ms - s * 1000));
    return b;
}

Stream::Stream(StreamConfig config, std::shared_ptr<Decoder> decoder, Runner runner)
    : config_(std::move(config)),
      decoder_(decoder ? std::move(decoder) : std::make_shared<Decoder>()),
      runner_(runner),
      // SKIMMER: m_TRperiod = JS8::Submode::period(m_nSubMode), setupJS8().
      TRperiod_(static_cast<int>(submode::period(config_.submode))),
      d2_(NMAX, 0),
      buffer_(MaxBufferSize, 0) {
    if (config_.chunk == 0) config_.chunk = 1;
    pending_.assign(config_.chunk, 0);
    if (runner_ == Runner::Thread) {
        jobD2_.assign(NMAX, 0);
        thread_ = std::thread([this] { worker(); });
    }
}

Stream::~Stream() {
    if (thread_.joinable()) {
        {
            std::lock_guard<std::mutex> lock(mu_);
            quit_ = true;
        }
        cv_.notify_all();
        thread_.join();
    }
}

/******************************************************************************/
// The stream's clock and chunks
/******************************************************************************/

// SKIMMER: MainWindow's construction, as at monitor start: m_detector made
// (clear() at "now"), setupJS8()'s FFTSize(JS8_NSPS / 2), then the start-up
// hold of the constructor (mainwindow.cpp:1316).
void Stream::start(int64_t utc_ms) {
    started_ = true;
    anchor_ms_ = utc_ms;
    samples_ = 0;
    pendingN_ = 0;
    now_ = clock(utc_ms);

    detectorClear();
    samplesPerFFT_ = NSPS / 2;

    // But do block the decoder's first run until 50% through next transmit period
    if (config_.startupHold) {
        lastTxStopTime_ = nextTransmitCycle() + static_cast<int64_t>(-TRperiod_ / 2) * 1000;
        note("#STARTUP\tlastTxStopTime=" + format_utc(*lastTxStopTime_));
    }
}

void Stream::push(const int16_t* x, std::size_t n, int64_t utc_ms) {
    if (!started_) {
        start(utc_ms);
    } else if (std::llabs(utc_ms - time_of(samples_ + static_cast<int64_t>(pendingN_))) > 1) {
        flush();
        anchor_ms_ = utc_ms;
        samples_ = 0;
    }
    push(x, n);
}

void Stream::push(const int16_t* x, std::size_t n) {
    if (!started_) start(0);
    const std::size_t c = config_.chunk;
    if (pendingN_ > 0) {
        const std::size_t take = std::min(n, c - pendingN_);
        std::copy_n(x, take, pending_.data() + pendingN_);
        pendingN_ += take;
        x += take;
        n -= take;
        if (pendingN_ < c) return;
        pendingN_ = 0;
        chunk(pending_.data(), c);
    }
    for (; n >= c; x += c, n -= c) chunk(x, c);
    std::copy_n(x, n, pending_.data());
    pendingN_ = n;
}

void Stream::flush() {
    if (pendingN_ == 0) return;
    const std::size_t n = pendingN_;
    pendingN_ = 0;
    chunk(pending_.data(), n);
}

// One sound card buffer: Detector::writeData "takes the time of the data as
// the following assuming no latency", here the time of its first sample (an
// idealised zero-buffering model: live, it reads the clock once the last
// frame is in, a buffer plus the backend's latency later; see js8_stream.h); the
// framesWritten -> MainWindow::dataSink connection is queued, so dataSink
// runs once the whole buffer has come, just after its last sample.
void Stream::chunk(const int16_t* x, std::size_t n) {
    now_ = clock(time_of(samples_));
    const auto ks = writeData(x, n);
    samples_ += static_cast<int64_t>(n);
    now_ = clock(time_of(samples_));
    if (runner_ == Runner::Thread) pump();
    for (const int k : ks) dataSink(k);
}

/******************************************************************************/
// Detector (Detector.cpp). SKIMMER: NDOWN is 1 (4 in the reference, from 48
// kHz) and the FIR is skipped; period JS8_NTMAX (60) throughout.
/******************************************************************************/

void Stream::detectorClear() {
    resetBufferPosition();
    resetBufferContent();
}

void Stream::resetBufferPosition() {
    const int64_t now = now_;
    const unsigned period = NTMAX;
    const unsigned msInPeriod = static_cast<unsigned>((now % 86400000LL) % (period * 1000));
    const int prevKin = params_.kin;

    params_.kin = static_cast<int>(
        std::min((msInPeriod * static_cast<unsigned>(RX_SAMPLE_RATE)) / 1000, static_cast<unsigned>(NMAX)));
    bufferPos_ = 0;
    ns_ = static_cast<int>(secondInPeriod());

    const int delta = params_.kin - prevKin;

    char b[96];
    std::snprintf(b, sizeof b, "#DETECTOR\tadvancing detector buffer from %d to %d delta %d", prevKin, params_.kin,
                  delta);
    note(b);

    if (delta < 0) {
        std::rotate(d2_.begin(), d2_.begin() - delta, d2_.end());
    } else {
        std::rotate(d2_.rbegin(), d2_.rbegin() + delta, d2_.rend());
    }
}

void Stream::resetBufferContent() { std::fill(d2_.begin(), d2_.end(), 0); }

unsigned Stream::secondInPeriod() const {
    const int64_t now = now_;
    const unsigned secondInToday = static_cast<unsigned>((now % 86400000LL) / 1000);
    return secondInToday % NTMAX;
}

// The k values framesWritten() is emitted with, in order.
std::vector<int> Stream::writeData(const int16_t* data, std::size_t frames) {
    std::vector<int> written;

    const int ns = static_cast<int>(secondInPeriod());
    if (ns < ns_) {
        params_.kin = 0;
        bufferPos_ = 0;
    }
    ns_ = ns;

    const std::size_t framesAcceptable = static_cast<std::size_t>(NMAX - params_.kin);
    const std::size_t framesAccepted = std::min(frames, framesAcceptable);

    if (framesAccepted < frames) {
        char b[96];
        std::snprintf(b, sizeof b, "#DETECTOR\tdropped %zu frames of data on the floor! %d %d",
                      frames - framesAccepted, params_.kin, ns);
        note(b);
    }

    for (auto remaining = framesAccepted; remaining;) {
        const std::size_t numFramesProcessed = std::min(samplesPerFFT_ - bufferPos_, remaining);

        std::copy_n(&data[framesAccepted - remaining], numFramesProcessed, &buffer_[bufferPos_]);

        bufferPos_ += numFramesProcessed;

        if (bufferPos_ == samplesPerFFT_) {
            if (params_.kin >= 0 && params_.kin < static_cast<int>(NTMAX * 12000 - samplesPerFFT_)) {
                for (std::size_t i = 0; i < samplesPerFFT_; ++i) {
                    d2_[params_.kin++] = buffer_[i];  // SKIMMER: m_filter.downSample(&m_buffer[i * NDOWN])
                }
            }
            written.push_back(params_.kin);  // Q_EMIT framesWritten (dec_data.params.kin);
            bufferPos_ = 0;
        }
        remaining -= numFramesProcessed;
    }
    return written;
}

/******************************************************************************/
// MainWindow (mainwindow.cpp). SKIMMER: monitoring on, not transmitting; the
// settings from StreamConfig.
/******************************************************************************/

// Only what touches d2, m_ihsym and calls decode(): the waterfall's FFT,
// spectrum and signal meter are display only (the decoder never reads them).
void Stream::dataSink(int64_t frames) {
    int k(static_cast<int>(frames));
    if (sinkK0_ == 999999999) {
        ihsym_ = int((float)frames / (float)NSPS) * 2;
        sinkJa_ = k;
        sinkK0_ = k;
    }

    // cap ihsym based on the period max
    ihsym_ = ihsym_ % (TRperiod_ * RX_SAMPLE_RATE / NSPS * 2);

    const int jstep = NSPS / 2;

    if (k >= 2048 && k <= NMAX) {
        if (k < sinkK0_) {
            // Start a new data block
            sinkJa_ = 0;
            ihsym_ = 0;
            std::fill(d2_.begin() + k, d2_.end(), 0);
        }

        sinkK0_ = k;
        sinkJa_ += jstep;

        ++ihsym_;
    } else if (k < 2048)
        ihsym_ = 0;

    // make sure ja is equal to k so if we jump ahead in the buffer, everything resolves correctly
    sinkJa_ = k;

    if (ihsym_ <= 0) return;

    decode(k);
}

bool Stream::decode(int k) {
    int kZero = decodeK0_;
    decodeK0_ = k;

    if (k == kZero) {
        return false;
    }

    decodeEnqueueReadyExperiment(k, kZero);

    // SKIMMER: if(m_transmitting) return false; never here.

    if (decoderBusyStartTime_ && msecsTo(*decoderBusyStartTime_, now_) < 1000) {
        return false;
    }

    int threshold = config_.submode == Slow ? 4000 : 2000;  // two seconds
    if (isInDecodeDelayThreshold(threshold)) {
        return false;
    }

    int submode = -1;
    if (!decodeProcessQueue(&submode)) {
        return false;
    }

    decodeStart();

    return true;
}

bool Stream::decodeEnqueueReadyExperiment(int k, int /*k0*/) {
    // static QMap<qint32, QList<qint32>> submodes: iterated in key order,
    // each with the one alt 0.
    static constexpr int submodes[] = {Normal, Fast, Turbo, Slow, Ultra};  // HL2TRX: Ultra, if config_.ultra

    constexpr int maxSamples = RX_SAMPLE_SIZE;
    constexpr int oneSecondSamples = RX_SAMPLE_RATE;

    int decodes = 0;

    const bool multi = config_.multi;

    for (const int submode : submodes) {
        if (submode == Ultra && !config_.ultra) continue;  // HL2TRX
        // SKIMMER: everySecond = m_wideGraph->shouldAutoSyncSubmode(submode),
        // false with auto sync off, and its branch left out.
        if (!multi && submode != config_.submode) {
            continue;
        }

        const int alt = 0;
        const int cycle = submode::computeAltCycleForDecode(submode, k, alt * oneSecondSamples);
        const int cycleFrames = static_cast<int>(submode::framesPerCycle(submode));
        const int cycleFramesNeeded = static_cast<int>(submode::framesForSymbols(submode));
        int cycleFramesReady = k - (cycle * cycleFrames);
        if (cycleFramesReady < 0) {
            cycleFramesReady = k + (maxSamples - (cycle * cycleFrames));
        }

        if (!lastDecodeStartMap_.count(submode)) {
            lastDecodeStartMap_[submode] = cycle * cycleFrames;
        }

        const int lastDecodeStart = lastDecodeStartMap_[submode];
        int incrementedBy = k - lastDecodeStart;
        if (k < lastDecodeStart) {
            incrementedBy = maxSamples - lastDecodeStart + k;
        }

        if ((incrementedBy >= 1.5 * oneSecondSamples && cycleFramesReady >= cycleFramesNeeded) ||
            (incrementedBy >= oneSecondSamples && cycleFramesReady >= cycleFramesNeeded - 1.5 * oneSecondSamples) ||
            (incrementedBy >= oneSecondSamples && cycleFramesReady < 1.5 * oneSecondSamples)) {
            DecodeParams d;
            d.submode = submode;
            d.start = cycle * cycleFrames;
            d.sz = cycleFramesReady;
            decoderQueue_.push_back(d);
            decodes++;

            lastDecodeStartMap_[submode] = k;
        }
    }

    return decodes > 0;
}

bool Stream::decodeProcessQueue(int* pSubmode) {
    if (decoderBusy_) {
        return false;
    }

    if (decoderQueue_.empty()) {
        return false;
    }

    int submode = -1;

    const bool multi = config_.multi;

    params_.nsubmodes = 0;

    for (const auto& params : decoderQueue_) {
        if (!multi && params.submode != config_.submode) {
            continue;
        }

        if (submode == -1 || params.submode < submode) {
            submode = params.submode;
        }

        switch (params.submode) {
            case Normal:
                params_.kposA = params.start;
                params_.kszA = params.sz;
                params_.nsubmodes |= (params.submode + 1);
                break;
            case Fast:
                params_.kposB = params.start;
                params_.kszB = params.sz;
                params_.nsubmodes |= (params.submode << 1);
                break;
            case Turbo:
                params_.kposC = params.start;
                params_.kszC = params.sz;
                params_.nsubmodes |= (params.submode << 1);
                break;
            case Slow:
                params_.kposE = params.start;
                params_.kszE = params.sz;
                params_.nsubmodes |= (params.submode << 1);
                break;
            case Ultra:  // HL2TRX: as JS8Call 3's
                params_.kposI = params.start;
                params_.kszI = params.sz;
                params_.nsubmodes |= (params.submode << 1);
                break;
        }
    }
    decoderQueue_.clear();

    if (submode == -1) {
        return false;
    }

    // SKIMMER: shouldDisplayDecodeAttempts() || isAutoSyncEnabled().
    params_.syncStats = config_.syncStats;
    params_.newdat = true;

    const auto period_unsigned = submode::period(submode);
    const auto period_signed = (int)period_unsigned;
    // t = now.addSecs(2 - period): its hh, mm and ss.
    const int64_t t = now_ + static_cast<int64_t>(2 - period_signed) * 1000;
    const int64_t secs = floor_div(t, 1000);
    const int sod = static_cast<int>(secs - floor_div(secs, 86400) * 86400);
    const int ihr = sod / 3600;
    const int imin = sod / 60 % 60;
    const int isec = sod % 60;

    params_.nutc = code_time(ihr, imin, static_cast<int>(isec - isec % period_unsigned));
    params_.nfqso = config_.nfqso;  // freq()
    params_.nfa = config_.nfa;      // m_wideGraph->filterEnabled() ? filterMinimum() : 0
    params_.nfb = config_.nfb;      // m_wideGraph->filterEnabled() ? filterMaximum() : 5000

    if (pSubmode) *pSubmode = submode;

    return true;
}

void Stream::decodeStart() {
    if (decoderBusy_) {
        return;
    }

    decodeBusy(true);

    if (on_run) on_run(Run{now_, params_});

    // m_decoder.decode(): the worker copies dec_data now, then runs.
    if (runner_ == Runner::Synchronous) {
        const DecParams params = params_;
        decoder_->decode(d2_.data(), params, [this](const event::Variant& e) { processDecodeEvent(e); });
    } else {
        {
            std::lock_guard<std::mutex> lock(mu_);
            std::copy(d2_.begin(), d2_.end(), jobD2_.begin());
            jobParams_ = params_;
            job_ = true;
        }
        cv_.notify_all();
    }
}

void Stream::decodeBusy(bool b) {
    decoderBusy_ = b;

    if (decoderBusy_) {
        decoderBusyStartTime_ = now_;
    }
}

void Stream::decodeDone() {
    params_.newdat = false;

    for (auto it = messageDupeCache_.begin(); it != messageDupeCache_.end();) {
        if (secsTo(it->second, now_) > submode::period(it->first.first)) {
            it = messageDupeCache_.erase(it);
        } else {
            ++it;
        }
    }

    decodeBusy(false);
}

// The next second that is a multiple of m_TRperiod since the epoch (the
// next one after, if now is one), plus a second.
int64_t Stream::nextTransmitCycle() const {
    const int64_t timestamp = floor_div(now_, 1000) * 1000;  // t.setHMS(): the ms dropped

    int secondsSinceEpoch = static_cast<int>(timestamp / 1000);
    int delta = roundUp(secondsSinceEpoch, TRperiod_) + 1 - secondsSinceEpoch;
    return timestamp + static_cast<int64_t>(delta) * 1000;
}

bool Stream::isInDecodeDelayThreshold(int ms) const {
    if (!lastTxStopTime_) {
        return false;
    }

    return msecsTo(*lastTxStopTime_, now_) < ms;
}

// The DecodeStarted, DecodeFinished and Decoded parts of processDecodeEvent
// that decide what is kept: the dedupe, and decodeDone() at the end of a run.
// now_ is when the event is handled: with Runner::Synchronous the run's
// start for all of them (zero latency, as js8ref-decode). The reference reads
// QDateTime::currentDateTimeUtc() as its GUI thread handles each one
// (mainwindow.cpp:3851, 3946), later for frames found later in the run, so
// a repeat near the dedupe's boundary (Turbo frames 3.1 s apart, accepted
// twice here) can go either way live.
void Stream::processDecodeEvent(const event::Variant& e) {
    if (const auto* d = std::get_if<event::Decoded>(&e)) {
        DecodedText decodedtext(*d);
        std::pair<int, std::string> dedupeKey(decodedtext.submode(), decodedtext.frame());

        bool dup = false;
        if (const auto it = messageDupeCache_.find(dedupeKey); it != messageDupeCache_.end()) {
            if (secsTo(it->second, now_) < 0.5 * submode::period(decodedtext.submode())) {
                dup = true;
            }
        }

        if (!dup) messageDupeCache_[dedupeKey] = now_;
        if (on_decode) on_decode(Decode{*d, decodedtext, !dup, now_});
        return;
    }

    if (on_event) on_event(e, now_);
    if (std::holds_alternative<event::DecodeFinished>(e)) decodeDone();
}

/******************************************************************************/
// Runner::Thread: JS8::Decoder's Worker
/******************************************************************************/

void Stream::worker() {
    name_thread("js8 decoder");
    std::unique_lock<std::mutex> lock(mu_);
    for (;;) {
        cv_.wait(lock, [this] { return quit_ || job_; });
        if (quit_) return;
        // jobD2_ and jobParams_ are the worker's from here to job_ = false,
        // which is set as DecodeFinished is queued, in the same critical
        // section: the decoder touches neither after emitting it. The caller
        // may pump that event, see the stream idle and hand over the next
        // job before decode() has even returned; set any later, job_ = false
        // would wipe that job out and leave the stream busy for good
        // (JS8Call's Worker counts its requests with a semaphore, so none is
        // ever lost). The wait below then finds the new job at once.
        lock.unlock();
        decoder_->decode(jobD2_.data(), jobParams_, [this](const event::Variant& e) {
            const bool finished = std::holds_alternative<event::DecodeFinished>(e);
            {
                std::lock_guard<std::mutex> l(mu_);
                events_.push_back(e);
                if (finished) job_ = false;
            }
            if (finished) cv_.notify_all();
        });
        workerCpuS_.store(thread_cpu_s(), std::memory_order_relaxed);
        lock.lock();
    }
}

void Stream::pump() {
    if (runner_ != Runner::Thread) return;
    std::vector<event::Variant> events;
    {
        std::lock_guard<std::mutex> lock(mu_);
        events.swap(events_);
    }
    for (const auto& e : events) processDecodeEvent(e);
}

void Stream::wait_idle() {
    if (runner_ != Runner::Thread) return;
    std::unique_lock<std::mutex> lock(mu_);
    cv_.wait(lock, [this] { return !job_; });
}

}  // namespace skimmer::js8
