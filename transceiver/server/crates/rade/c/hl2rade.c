/* The RADE transmitter for hl2trx (hl2rade.h). What rade_c's rade_open() does for a V1 transmitter, with the
 * encoder's weights from a blob instead of compiled-in arrays (the arrays are 25 MB of source: vendor/update.sh); V2's
 * is c/hl2rade_v2.c's, the speech analysis this file's for both. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "config.h"
#include "hl2rade.h"
#include "hl2rade_v2.h"
#include "nnet.h"
#include "rade_speech.h"
#include "rade_tx.h"
#include "rade_text.h"

/* rade_tx_init() names the compiled-in weights when it's given no model: it is always given one here, so the list is
 * empty. */
const WeightArray radeenc_arrays[] = {{NULL, 0, 0, NULL}};

/* Opus's assertions (ENABLE_HARDENING), as Opus's own celt.c has it. */
void celt_fatal(const char *str, const char *file, int line)
{
    fprintf(stderr, "Fatal (internal) error in %s, line %d: %s\n", file, line, str);
    abort();
}

struct hl2rade_tx {
    /* V2's, or NULL: then tx and text are V1's. */
    hl2rade_v2 *v2;
    rade_tx_state tx;
    rade_speech_enc *speech;
    rade_text_t text;
};

static hl2rade_tx *open_v1(const void *weights, int len);

hl2rade_tx *hl2rade_tx_open(int version, const void *weights, int len)
{
    hl2rade_tx *t;
    if (version == HL2RADE_V1)
        return open_v1(weights, len);
    if (version != HL2RADE_V2)
        return NULL;
    t = (hl2rade_tx *)calloc(1, sizeof(*t));
    if (t == NULL)
        return NULL;
    if ((t->v2 = hl2rade_v2_open(weights, len)) == NULL || (t->speech = rade_speech_enc_open()) == NULL) {
        hl2rade_tx_close(t);
        return NULL;
    }
    return t;
}

static hl2rade_tx *open_v1(const void *weights, int len)
{
    /* rade_open()'s V1 transmitter: bottleneck 3, auxiliary data, no band-pass filter. */
    const int bottleneck = 3, auxdata = 1, bpf_en = 0;
    WeightArray *list = NULL;
    RADEEnc model;
    hl2rade_tx *t;

    if (weights == NULL || len <= 0 || parse_weights(&list, weights, len) <= 0)
        return NULL;
    /* rade_tx_init()'s input size: the features and the auxiliary bit, RADE_FRAMES_PER_STEP frames at a time. */
    if (init_radeenc(&model, list, (RADE_NUM_FEATURES + (auxdata ? 1 : 0)) * RADE_FRAMES_PER_STEP) != 0) {
        free(list);
        return NULL;
    }
    /* (The model points into the blob, not the list.) */
    free(list);

    t = (hl2rade_tx *)calloc(1, sizeof(*t));
    if (t == NULL)
        return NULL;
    if (rade_tx_init(&t->tx, &model, bottleneck, auxdata, bpf_en) != 0 || (t->speech = rade_speech_enc_open()) == NULL
        || (t->text = rade_text_create()) == NULL) {
        hl2rade_tx_close(t);
        return NULL;
    }
    return t;
}

void hl2rade_tx_close(hl2rade_tx *t)
{
    if (t == NULL)
        return;
    hl2rade_v2_close(t->v2);
    if (t->speech != NULL)
        rade_speech_enc_close(t->speech);
    if (t->text != NULL)
        rade_text_destroy(t->text);
    free(t);
}

int hl2rade_n_features(const hl2rade_tx *t) { return t->v2 ? hl2rade_v2_n_features() : rade_tx_n_features_in(&t->tx); }
int hl2rade_n_tx_out(const hl2rade_tx *t) { return t->v2 ? hl2rade_v2_n_tx_out() : rade_tx_n_samples_out(&t->tx); }
int hl2rade_n_eoo_out(const hl2rade_tx *t) { return t->v2 ? hl2rade_v2_n_eoo_out() : rade_tx_n_eoo_out(&t->tx); }
int hl2rade_n_eoo_bits(const hl2rade_tx *t) { return t->v2 ? 0 : rade_tx_n_eoo_bits(&t->tx); }

void hl2rade_speech_frame(hl2rade_tx *t, const int16_t pcm[HL2RADE_FRAME], float features[HL2RADE_NB_FEATURES])
{
    rade_speech_enc_frame(t->speech, pcm, features);
}

/* RADE_COMP is two floats, real then imaginary: the interleaved buffer is an array of them. */
typedef char hl2rade_comp_is_two_floats[sizeof(RADE_COMP) == 2 * sizeof(float) ? 1 : -1];

int hl2rade_tx_frame(hl2rade_tx *t, const float *features, float *iq)
{
    if (t->v2)
        return hl2rade_v2_frame(t->v2, features, iq);
    return rade_tx_process(&t->tx, (RADE_COMP *)iq, features);
}

int hl2rade_tx_eoo(hl2rade_tx *t, float *iq)
{
    if (t->v2)
        return hl2rade_v2_eoo(t->v2, iq);
    return rade_tx_state_eoo(&t->tx, (RADE_COMP *)iq);
}

void hl2rade_set_eoo_bits(hl2rade_tx *t, const float *bits)
{
    if (!t->v2)
        rade_tx_state_set_eoo_bits(&t->tx, bits);
}

void hl2rade_callsign_bits(hl2rade_tx *t, const char *call, int len, float *bits)
{
    if (!t->v2)
        rade_text_generate_tx_string(t->text, call, len, bits, rade_tx_n_eoo_bits(&t->tx));
}

void hl2rade_set_callsign(hl2rade_tx *t, const char *call, int len)
{
    /* V1's end-of-over frame carries 180 bits. */
    float bits[256];
    int n;
    if (t->v2) {
        hl2rade_v2_set_callsign(t->v2, call, len);
        return;
    }
    n = rade_tx_n_eoo_bits(&t->tx);
    if (n > (int)(sizeof(bits) / sizeof(bits[0])))
        abort();
    rade_text_generate_tx_string(t->text, call, len, bits, n);
    rade_tx_state_set_eoo_bits(&t->tx, bits);
}

int hl2rade_callsign_symbols(const hl2rade_tx *t, const char *call, int len, float *symbols, int n)
{
    return t->v2 ? hl2rade_v2_callsign_symbols(call, len, symbols, n) : 0;
}
