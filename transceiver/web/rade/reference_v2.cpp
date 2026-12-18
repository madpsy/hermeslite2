// The V2 receiver's golden vectors (build.sh vectors), as reference.cpp is V1's: linked with the pinned rade_c as its
// own CMake build makes it (librade_internal.a, its Opus) and FreeDV's V2 callsign coding (freedv-backend's
// radev2-dev branch), it makes an over as FreeDV's V2 transmit step does (the server's golden speech,
// server/crates/rade/tests/data/speech.s16, three times over: 297 modem frames, streaming K6AQ, then the end-of-over
// frame; one callsign codeword is 112 frames, longer than the server's golden over), decodes it as FreeDV's V2
// receive step does, and writes into the directory given
//   rx_in_v2.f32       the input: 8 kHz real float32, full scale 1. Half a second of noise, the over (its real part at
//                      FreeDV's level, 16384 of 32767, moved up 20 Hz), half a second of noise; the noise white, 10 dB
//                      under the signal in 3 kHz
//   speech16_v2.f32    the speech decoded, 16 kHz float32, rounded to 16 bits as FreeDV's receive step makes it
//   expected_v2.json   for each rade_rx() call: the samples it took, then sync, whether it gave features, whether an
//                      end-of-over frame, the frequency offset and the mistune; the callsign read, how many times,
//                      the frame each was read in, the speech at 48 kHz (samples), the last SNR and offset
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

#include "rade_api.h"
#include "rade_speech.h"
#include "rade_text.h"

static std::string g_call;
static int g_calls = 0;
static int g_frame = 0;
static std::string g_at = "[";

static void on_text(rade_text_t, const char *txt, int len, void *)
{
    g_call.assign(txt, len);
    g_calls++;
    g_at += (g_at.size() > 1 ? "," : "") + std::to_string(g_frame);
}

static std::vector<char> get(const std::string &path)
{
    FILE *f = fopen(path.c_str(), "rb");
    if (!f) {
        fprintf(stderr, "reference_v2: can't read %s\n", path.c_str());
        exit(1);
    }
    std::vector<char> b;
    char buf[65536];
    size_t n;
    while ((n = fread(buf, 1, sizeof buf, f)) > 0) b.insert(b.end(), buf, buf + n);
    fclose(f);
    return b;
}

static void put(const std::string &path, const void *data, size_t bytes)
{
    FILE *f = fopen(path.c_str(), "wb");
    if (!f || fwrite(data, 1, bytes, f) != bytes || fclose(f) != 0) {
        fprintf(stderr, "reference_v2: can't write %s\n", path.c_str());
        exit(1);
    }
}

int main(int argc, char **argv)
{
    if (argc != 3) {
        fprintf(stderr, "usage: reference_v2 <speech.s16> <dir>\n");
        return 1;
    }
    const std::string dir = argv[2];
    const float FS = 8000, FOFF = 20, SNR3K = 10;
    const int LOOPS = 3;
    rade_initialize();

    // The over, as FreeDV's V2 transmit step makes it.
    std::vector<char> raw = get(argv[1]);
    std::vector<int16_t> one(raw.size() / 2), speech;
    for (size_t k = 0; k < one.size(); k++) one[k] = (int16_t)((uint8_t)raw[2 * k] | ((uint8_t)raw[2 * k + 1] << 8));
    for (int i = 0; i < LOOPS; i++) speech.insert(speech.end(), one.begin(), one.end());
    struct rade *t = rade_open((char *)"", RADE_USE_C_ENCODER | RADE_USE_C_DECODER | RADE_MODE_V2 | RADE_VERBOSE_0);
    rade_speech_enc *enc = rade_speech_enc_open();
    rade_text_t ttext = rade_text_create();
    rade_text_generate_tx_string(ttext, "K6AQ", 4);
    const int nfin = rade_n_features_in_out(t), ntx = rade_n_tx_out(t), neoo = rade_n_tx_eoo_out(t);
    const int per = nfin / RADE_SPEECH_NB_FEATURES, frames = (int)speech.size() / (per * RADE_SPEECH_FRAME_SAMPLES);
    std::vector<RADE_COMP> modem, out(std::max(ntx, neoo));
    std::vector<float> fin(nfin);
    const int16_t *p = speech.data();
    for (int m = 0; m < frames; m++) {
        for (int f = 0; f < per; f++, p += RADE_SPEECH_FRAME_SAMPLES)
            rade_speech_enc_frame(enc, p, &fin[f * RADE_SPEECH_NB_FEATURES]);
        rade_tx_set_data_symbol(t, rade_text_tx_next_symbol(ttext));
        int n = rade_tx(t, out.data(), fin.data());
        modem.insert(modem.end(), out.begin(), out.begin() + n);
    }
    int ne = rade_tx_eoo(t, out.data());
    modem.insert(modem.end(), out.begin(), out.begin() + ne);

    // The input.
    const size_t n = modem.size(), lead = 4000;
    std::vector<float> in(lead + n + lead, 0.f);
    double ps = 0;
    for (size_t k = 0; k < n; k++) {
        double ph = 2 * M_PI * FOFF * k / FS;
        float re = modem[k].real * cos(ph) - modem[k].imag * sin(ph);
        in[lead + k] = re * RADE_INT16_SCALE / 32767.f;
        ps += (double)in[lead + k] * in[lead + k];
    }
    ps /= n;
    const double var = ps / pow(10, SNR3K / 10) * 4.0 / 3.0;
    uint32_t seed = 12345;
    auto uniform = [&]() {
        seed = seed * 1664525u + 1013904223u;
        return ((seed >> 8) + 0.5) / 16777216.0;
    };
    for (size_t k = 0; k < in.size(); k += 2) {
        double r = sqrt(-2 * log(uniform())), th = 2 * M_PI * uniform();
        in[k] += (float)(sqrt(var) * r * cos(th));
        if (k + 1 < in.size()) in[k + 1] += (float)(sqrt(var) * r * sin(th));
    }
    put(dir + "/rx_in_v2.f32", in.data(), in.size() * sizeof(float));

    // The receiver, as FreeDV's V2 receive step drives it (its samples times 2 / RADE_INT16_SCALE: full scale 1 here
    // is its 32767).
    struct rade *r = rade_open((char *)"", RADE_USE_C_ENCODER | RADE_USE_C_DECODER | RADE_MODE_V2 | RADE_VERBOSE_0);
    rade_speech_dec *dec = rade_speech_dec_open();
    rade_text_t text = rade_text_create();
    rade_text_set_rx_callback(text, on_text, nullptr);
    rade_bwe *bwe = rade_bwe_open();
    if (!bwe) {
        fprintf(stderr, "reference_v2: the library has no bandwidth extension\n");
        return 1;
    }
    const int nf = rade_n_features_in_out(r);
    std::vector<float> features(nf), sp16;
    size_t n48 = 0;
    int16_t bwe_in[RADE_BWE_MAX_FRAME_SAMPLES], bwe_out[RADE_BWE_MAX_FRAME_SAMPLES * RADE_BWE_OUTPUT_PER_INPUT];
    int nbwe = 0;
    std::vector<RADE_COMP> cin(rade_nin_max(r));
    float pending[RADE_SPEECH_NB_FEATURES];
    int npending = 0, prev_sync = 0;
    std::string calls = "[";
    size_t at = 0;
    for (;;) {
        int nin = rade_nin(r);
        if (at + nin > in.size()) break;
        for (int i = 0; i < nin; i++) cin[i] = {in[at + i] * (32767.f * 2.0f / RADE_INT16_SCALE), 0.f};
        at += nin;
        int has_eoo = 0;
        int nout = rade_rx(r, features.data(), &has_eoo, nullptr, cin.data());
        if (nout > 0) {
            g_frame++;
            rade_text_rx_symbol(text, rade_rx_get_data_symbol(r));
        }
        if (!has_eoo) {
            for (int i = 0; i < nout; i++) {
                pending[npending++] = features[i];
                if (npending == RADE_SPEECH_NB_FEATURES) {
                    npending = 0;
                    float pcm[RADE_SPEECH_FRAME_SAMPLES];
                    rade_speech_dec_frame(dec, pending, pcm);
                    for (float s : pcm) {
                        int16_t q = (int16_t)floor(.5 + std::min(32767.f, std::max(-32767.f, 32768.f * s)));
                        sp16.push_back(q / 32768.f);
                        bwe_in[nbwe++] = q;
                        if (nbwe == RADE_BWE_MAX_FRAME_SAMPLES) {
                            n48 += rade_bwe_process(bwe, bwe_in, nbwe, bwe_out);
                            nbwe = 0;
                        }
                    }
                }
            }
        }
        // (the step checks sync once a block: here a call is a block)
        int sync = rade_sync(r);
        if (prev_sync && !sync) rade_text_rx_reset(text);
        prev_sync = sync;
        char buf[112];
        snprintf(buf, sizeof buf, "%s[%d,%d,%d,%d,%.2f,%d]", calls.size() > 1 ? "," : "", nin, sync,
                 nout > 0 && !has_eoo, has_eoo, rade_freq_offset(r), rade_mistune(r));
        calls += buf;
    }
    calls += "]";
    g_at += "]";
    put(dir + "/speech16_v2.f32", sp16.data(), sp16.size() * sizeof(float));
    std::string json = "{\n  \"callsign\": \"" + g_call + "\",\n  \"callsigns\": " + std::to_string(g_calls) +
                       ",\n  \"callsignAt\": " + g_at + ",\n  \"speech48\": " + std::to_string(n48) +
                       ",\n  \"snr\": " + std::to_string(rade_snrdB_3k_est(r)) + ",\n  \"freqOffset\": " +
                       std::to_string(rade_freq_offset(r)) + ",\n  \"calls\": " + calls + "\n}\n";
    put(dir + "/expected_v2.json", json.data(), json.size());
    printf("reference_v2: %zu samples in (%d frames), %zu speech samples out, callsign \"%s\" (%d, frames %s), "
           "offset %.1f Hz\n",
           in.size(), frames, sp16.size(), g_call.c_str(), g_calls, g_at.c_str(), rade_freq_offset(r));
    return 0;
}
