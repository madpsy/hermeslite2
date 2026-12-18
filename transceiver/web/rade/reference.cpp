// The receiver's golden vectors (build.sh vectors): linked with the pinned rade_c as its own CMake build makes it
// (librade_internal.a, its Opus) and FreeDV's callsign decoding, it decodes as FreeDV's receive step does
// (freedv-backend's RADEReceiveStep, through rade_c's API) an over made from the server's own golden modem file
// (server/crates/rade/tests/data/modem.f32: 33 modem frames, then the end-of-over frame carrying K6AQ) and writes into
// the directory given
//   rx_in.f32       the input: 8 kHz real float32, full scale 1. Half a second of noise, the over (its real part at
//                   FreeDV's level, 16383 of 32767, moved up 20 Hz), half a second of noise; the noise white, 10 dB
//                   under the signal in 3 kHz
//   speech16.f32    the speech decoded, 16 kHz float32, rounded to 16 bits as FreeDV's receive step makes it
//   speech48.f32    and through FreeDV's next step, the bandwidth extension (BandwidthExpandStep): 48 kHz float32
//   expected.json   for each rade_rx() call: the samples it took, then sync, whether it gave features, whether an
//                   end-of-over frame, and the frequency offset; the callsign read and the last SNR and offset
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <algorithm>
#include <cstdlib>
#include <string>
#include <vector>

#include "rade_api.h"
#include "rade_speech.h"
#include "rade_text.h"

static std::string g_call;
static int g_calls = 0;

static void on_text(rade_text_t, const char *txt, int len, void *)
{
    g_call.assign(txt, len);
    g_calls++;
}

static std::vector<float> get(const std::string &path)
{
    FILE *f = fopen(path.c_str(), "rb");
    if (!f) {
        fprintf(stderr, "reference: can't read %s\n", path.c_str());
        exit(1);
    }
    std::vector<float> v;
    float x;
    while (fread(&x, sizeof x, 1, f) == 1) v.push_back(x);
    fclose(f);
    return v;
}

static void put(const std::string &path, const void *data, size_t bytes)
{
    FILE *f = fopen(path.c_str(), "wb");
    if (!f || fwrite(data, 1, bytes, f) != bytes || fclose(f) != 0) {
        fprintf(stderr, "reference: can't write %s\n", path.c_str());
        exit(1);
    }
}

int main(int argc, char **argv)
{
    if (argc != 3) {
        fprintf(stderr, "usage: reference <modem.f32> <dir>\n");
        return 1;
    }
    const std::string dir = argv[2];
    const float FS = 8000, FOFF = 20, SNR3K = 10;

    // The input.
    std::vector<float> modem = get(argv[1]);
    const size_t n = modem.size() / 2, lead = 4000;
    std::vector<float> in(lead + n + lead, 0.f);
    double ps = 0;
    for (size_t k = 0; k < n; k++) {
        double ph = 2 * M_PI * FOFF * k / FS;
        float re = modem[2 * k] * cos(ph) - modem[2 * k + 1] * sin(ph);
        in[lead + k] = re * 16383.f / 32767.f;
        ps += (double)in[lead + k] * in[lead + k];
    }
    ps /= n;
    // white noise of variance var over 0..4 kHz: var/4000 a hertz, so 3 kHz of it var*3/4
    const double var = ps / pow(10, SNR3K / 10) * 4.0 / 3.0;
    uint32_t seed = 12345;
    auto uniform = [&]() {
        seed = seed * 1664525u + 1013904223u;
        return ((seed >> 8) + 0.5) / 16777216.0;
    };
    for (size_t k = 0; k < in.size(); k += 2) {
        double r = sqrt(-2 * log(uniform())), t = 2 * M_PI * uniform();
        in[k] += (float)(sqrt(var) * r * cos(t));
        if (k + 1 < in.size()) in[k + 1] += (float)(sqrt(var) * r * sin(t));
    }
    put(dir + "/rx_in.f32", in.data(), in.size() * sizeof(float));

    // The receiver, as FreeDV's receive step drives it.
    rade_initialize();
    struct rade *r = rade_open((char *)"", RADE_VERBOSE_0);
    rade_speech_dec *dec = rade_speech_dec_open();
    rade_text_t text = rade_text_create();
    rade_text_set_rx_callback(text, on_text, nullptr);
    const int nf = rade_n_features_in_out(r), nbits = rade_n_eoo_bits(r);
    std::vector<float> features(nf), eoo(nbits), speech, speech48;
    rade_bwe *bwe = rade_bwe_open();
    if (!bwe) {
        fprintf(stderr, "reference: the library has no bandwidth extension\n");
        return 1;
    }
    int16_t bwe_in[RADE_BWE_MAX_FRAME_SAMPLES], bwe_out[RADE_BWE_MAX_FRAME_SAMPLES * RADE_BWE_OUTPUT_PER_INPUT];
    int nbwe = 0;
    std::vector<RADE_COMP> cin(rade_nin_max(r));
    float pending[RADE_SPEECH_NB_FEATURES];
    int npending = 0;
    std::string calls = "[";
    size_t at = 0;
    for (;;) {
        int nin = rade_nin(r);
        if (at + nin > in.size()) break;
        for (int i = 0; i < nin; i++) cin[i] = {in[at + i], 0.f};
        at += nin;
        int has_eoo = 0;
        int nout = rade_rx(r, features.data(), &has_eoo, eoo.data(), cin.data());
        if (has_eoo) {
            rade_text_rx(text, eoo.data(), nbits / 2);
        } else {
            for (int i = 0; i < nout; i++) {
                pending[npending++] = features[i];
                if (npending == RADE_SPEECH_NB_FEATURES) {
                    npending = 0;
                    float pcm[RADE_SPEECH_FRAME_SAMPLES];
                    rade_speech_dec_frame(dec, pending, pcm);
                    for (float s : pcm) {
                        int16_t q = (int16_t)floor(.5 + std::min(32767.f, std::max(-32767.f, 32768.f * s)));
                        speech.push_back(q / 32768.f);
                        bwe_in[nbwe++] = q;
                        if (nbwe == RADE_BWE_MAX_FRAME_SAMPLES) {
                            int m = rade_bwe_process(bwe, bwe_in, nbwe, bwe_out);
                            for (int j = 0; j < m; j++) speech48.push_back(bwe_out[j] / 32768.f);
                            nbwe = 0;
                        }
                    }
                }
            }
        }
        char buf[96];
        snprintf(buf, sizeof buf, "%s[%d,%d,%d,%d,%.2f]", calls.size() > 1 ? "," : "", nin, rade_sync(r),
                 nout > 0 && !has_eoo, has_eoo, rade_freq_offset(r));
        calls += buf;
    }
    calls += "]";
    put(dir + "/speech16.f32", speech.data(), speech.size() * sizeof(float));
    put(dir + "/speech48.f32", speech48.data(), speech48.size() * sizeof(float));
    std::string json = "{\n  \"callsign\": \"" + g_call + "\",\n  \"callsigns\": " + std::to_string(g_calls) +
                       ",\n  \"snr\": " + std::to_string(rade_snrdB_3k_est(r)) + ",\n  \"freqOffset\": " +
                       std::to_string(rade_freq_offset(r)) + ",\n  \"calls\": " + calls + "\n}\n";
    put(dir + "/expected.json", json.data(), json.size());
    printf("reference: %zu samples in, %zu speech samples out, callsign \"%s\" (%d), offset %.1f Hz\n", in.size(),
           speech.size(), g_call.c_str(), g_calls, rade_freq_offset(r));
    return 0;
}
