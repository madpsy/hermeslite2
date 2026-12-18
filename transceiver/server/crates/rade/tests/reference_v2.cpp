// The V2 golden vectors' maker (vendor/update.sh vectors), as tests/reference.cpp is V1's: linked with the pinned
// rade_c as its own CMake build makes it (librade_internal.a, its Opus) and FreeDV's V2 callsign coding
// (vendor/freedv_v2), it writes into the directory given
//   modem_v2.f32    what rade_c's API makes of speech.s16 (reference.cpp's) in V2, streaming the callsign K6AQ: every
//                   modem frame, then the end-of-over frame, complex float32 (re, im) interleaved
//   text_v2.f32     the first 2 x 112 data symbols streamed for VE3/KG6AOV/MM (two blocks), float32
// as FreeDV's V2 transmitter does it: rade_open() V2, rade_speech_enc_frame() per 10 ms,
// rade_tx_set_data_symbol(rade_text_tx_next_symbol()) and rade_tx() per modem frame, rade_tx_eoo().
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

#include "rade_api.h"
#include "rade_speech.h"
#include "rade_text.h"

static const char *CALL = "K6AQ";
static const char *LONG_CALL = "VE3/KG6AOV/MM";

static std::vector<char> get(const std::string &path)
{
    std::vector<char> b;
    FILE *f = fopen(path.c_str(), "rb");
    if (!f) {
        fprintf(stderr, "reference_v2: can't read %s\n", path.c_str());
        exit(1);
    }
    char buf[65536];
    size_t n;
    while ((n = fread(buf, 1, sizeof buf, f)) > 0)
        b.insert(b.end(), buf, buf + n);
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
    if (argc != 2) {
        fprintf(stderr, "usage: reference_v2 <dir>\n");
        return 1;
    }
    std::string dir = argv[1];
    std::vector<char> raw = get(dir + "/speech.s16");
    std::vector<int16_t> speech(raw.size() / 2);
    for (size_t k = 0; k < speech.size(); k++)
        speech[k] = (int16_t)((uint8_t)raw[2 * k] | ((uint8_t)raw[2 * k + 1] << 8));

    rade_initialize();
    struct rade *r = rade_open((char *)"", RADE_USE_C_ENCODER | RADE_USE_C_DECODER | RADE_MODE_V2 | RADE_VERBOSE_0);
    rade_speech_enc *enc = rade_speech_enc_open();
    rade_text_t text = rade_text_create();
    const int nf = rade_n_features_in_out(r), ntx = rade_n_tx_out(r), neoo = rade_n_tx_eoo_out(r);
    const int per = nf / RADE_SPEECH_NB_FEATURES, frames = (int)speech.size() / (per * RADE_SPEECH_FRAME_SAMPLES);
    rade_text_generate_tx_string(text, CALL, 4);

    std::vector<RADE_COMP> modem;
    std::vector<float> features(nf);
    std::vector<RADE_COMP> out(ntx > neoo ? ntx : neoo);
    const int16_t *p = speech.data();
    for (int m = 0; m < frames; m++) {
        for (int f = 0; f < per; f++, p += RADE_SPEECH_FRAME_SAMPLES)
            rade_speech_enc_frame(enc, p, &features[f * RADE_SPEECH_NB_FEATURES]);
        rade_tx_set_data_symbol(r, rade_text_tx_next_symbol(text));
        int n = rade_tx(r, out.data(), features.data());
        modem.insert(modem.end(), out.begin(), out.begin() + n);
    }
    int n = rade_tx_eoo(r, out.data());
    modem.insert(modem.end(), out.begin(), out.begin() + n);
    put(dir + "/modem_v2.f32", modem.data(), modem.size() * sizeof(RADE_COMP));

    rade_text_t t2 = rade_text_create();
    rade_text_generate_tx_string(t2, LONG_CALL, 13);
    std::vector<float> syms(2 * 112);
    for (float &s : syms)
        s = rade_text_tx_next_symbol(t2);
    put(dir + "/text_v2.f32", syms.data(), syms.size() * sizeof(float));
    printf("reference_v2: %zu modem samples (%d frames of %d, end of over %d)\n", modem.size(), frames, ntx, n);
    return 0;
}
