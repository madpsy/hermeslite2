// The golden vectors' maker (vendor/update.sh vectors): linked with the pinned rade_c as its own CMake build makes it
// (librade_internal.a, its Opus) and FreeDV's callsign coding, it writes into the directory given
//   speech.s16      the input: 33 modem frames' worth of 16 kHz speech-like sound (a voiced buzz with a wandering
//                   pitch, some noise, a syllabic envelope), mono s16le
//   modem.f32       what rade_c's API makes of it: every modem frame, then the end-of-over frame carrying K6AQ,
//                   complex float32 (re, im) interleaved
//   eoo_bits.f32    the end-of-over bits for K6AQ (rade_text_generate_tx_string), float32
// as FreeDV's transmitter does it: rade_open() V1, rade_speech_enc_frame() per 10 ms, rade_tx() per modem frame,
// rade_tx_set_eoo_bits() and rade_tx_eoo().
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

#include "rade_api.h"
#include "rade_speech.h"
#include "rade_text.h"

static const char *CALL = "K6AQ";
static const int FRAMES = 33;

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
    if (argc != 2) {
        fprintf(stderr, "usage: reference <dir>\n");
        return 1;
    }
    std::string dir = argv[1];
    rade_initialize();
    struct rade *r = rade_open((char *)"", RADE_VERBOSE_0);
    rade_speech_enc *enc = rade_speech_enc_open();
    rade_text_t text = rade_text_create();
    const int nf = rade_n_features_in_out(r), ntx = rade_n_tx_out(r), neoo = rade_n_tx_eoo_out(r);
    const int nbits = rade_n_eoo_bits(r), per = nf / RADE_SPEECH_NB_FEATURES;

    std::vector<int16_t> speech((size_t)FRAMES * per * RADE_SPEECH_FRAME_SAMPLES);
    unsigned seed = 1;
    double ph = 0;
    for (size_t k = 0; k < speech.size(); k++) {
        double t = k / 16000.0;
        double env = 0.5 + 0.5 * sin(2 * M_PI * 3.0 * t);
        double f0 = 110 + 40 * sin(2 * M_PI * 0.4 * t);
        ph += 2 * M_PI * f0 / 16000;
        if (ph > 2 * M_PI) ph -= 2 * M_PI;
        double s = 0;
        for (int h = 1; h < 20; h++) s += sin(h * ph) / h;
        seed = seed * 1103515245u + 12345u;
        double n = ((seed >> 16) & 0x7fff) / 32768.0 - 0.5;
        speech[k] = (int16_t)(6000 * env * (s * 0.6 + 0.2 * n));
    }
    put(dir + "/speech.s16", speech.data(), speech.size() * sizeof(int16_t));

    std::vector<float> bits(nbits);
    rade_text_generate_tx_string(text, CALL, 4, bits.data(), nbits);
    rade_tx_set_eoo_bits(r, bits.data());
    put(dir + "/eoo_bits.f32", bits.data(), bits.size() * sizeof(float));

    std::vector<RADE_COMP> modem;
    std::vector<float> features(nf);
    std::vector<RADE_COMP> out(ntx > neoo ? ntx : neoo);
    const int16_t *p = speech.data();
    for (int m = 0; m < FRAMES; m++) {
        for (int f = 0; f < per; f++, p += RADE_SPEECH_FRAME_SAMPLES)
            rade_speech_enc_frame(enc, p, &features[f * RADE_SPEECH_NB_FEATURES]);
        int n = rade_tx(r, out.data(), features.data());
        modem.insert(modem.end(), out.begin(), out.begin() + n);
    }
    int n = rade_tx_eoo(r, out.data());
    modem.insert(modem.end(), out.begin(), out.begin() + n);
    put(dir + "/modem.f32", modem.data(), modem.size() * sizeof(RADE_COMP));
    printf("reference: %zu speech samples, %zu modem samples (%d frames of %d, end of over %d)\n", speech.size(),
           modem.size(), FRAMES, ntx, n);
    return 0;
}
