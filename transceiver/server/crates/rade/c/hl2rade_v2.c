/* The RADE V2 transmitter for hl2trx (c/hl2rade_v2.h): what rade_c's rade_open(RADE_MODE_V2) and rade_tx_v2_init() do,
 * the encoder's weights from a blob instead of compiled-in arrays (vendor/update.sh), and FreeDV's V2 callsign coding,
 * renamed (c/text_v2_rename.h). */
#include <stdlib.h>
#include <string.h>

#include "config.h"
#include "cpu_support.h"
#include "nnet.h"
#include "hl2rade_v2.h"
#include "rade_tx_v2.h"
#include "text_v2_rename.h"
#include "../vendor/freedv_v2/src/pipeline/rade_text.h"

/* rade_tx_v2_init() takes the compiled-in weights: it isn't called here (hl2rade_v2_open() does its work), so the list
 * is empty. */
const WeightArray radeencv2_arrays[] = {{NULL, 0, 0, NULL}};

struct hl2rade_v2 {
    rade_tx_v2_state tx;
    rade_text_t text;
    int has_text;
};

hl2rade_v2 *hl2rade_v2_open(const void *weights, int len)
{
    WeightArray *list = NULL;
    hl2rade_v2 *t;

    if (weights == NULL || len <= 0 || parse_weights(&list, weights, len) <= 0)
        return NULL;
    t = (hl2rade_v2 *)calloc(1, sizeof(*t));
    if (t == NULL) {
        free(list);
        return NULL;
    }
    /* rade_tx_v2_init(), bpf_en 1 (rade_open's default for V2), with the blob's weights. */
    memset(&t->tx, 0, sizeof(t->tx));
    if (init_radeencv2(&t->tx.enc_model, list) != 0) {
        free(list);
        free(t);
        return NULL;
    }
    /* (The model points into the blob, not the list.) */
    free(list);
    memset(&t->tx.enc_state, 0, sizeof(t->tx.enc_state));
    rade_v2_ofdm_init(&t->tx.ofdm);
    t->tx.data_symbol = -1.0f;
    t->tx.arch = opus_select_arch();
    t->tx.bpf_en = 1;
    {
        float bandwidth = 2700.0f - 300.0f;
        float centre = (2700.0f + 300.0f) / 2.0f;
        int max_len = RADE_V2_NEOO > RADE_V2_NMF ? RADE_V2_NEOO : RADE_V2_NMF;
        rade_bpf_init(&t->tx.bpf, RADE_BPF_NTAP, (float)RADE_FS, bandwidth, centre, max_len);
    }
    if ((t->text = rade_text_create()) == NULL) {
        hl2rade_v2_close(t);
        return NULL;
    }
    return t;
}

void hl2rade_v2_close(hl2rade_v2 *t)
{
    if (t == NULL)
        return;
    if (t->text != NULL)
        rade_text_destroy(t->text);
    free(t);
}

int hl2rade_v2_n_features(void) { return rade_tx_v2_n_features_in(); }
int hl2rade_v2_n_tx_out(void) { return rade_tx_v2_n_samples_out(); }
int hl2rade_v2_n_eoo_out(void) { return rade_tx_v2_n_eoo_out(); }

int hl2rade_v2_frame(hl2rade_v2 *t, const float *features, float *iq)
{
    if (t->has_text)
        rade_tx_v2_set_data_symbol(&t->tx, rade_text_tx_next_symbol(t->text));
    return rade_tx_v2_process(&t->tx, (RADE_COMP *)iq, features);
}

int hl2rade_v2_eoo(hl2rade_v2 *t, float *iq) { return rade_tx_v2_eoo(&t->tx, (RADE_COMP *)iq); }

void hl2rade_v2_set_callsign(hl2rade_v2 *t, const char *call, int len)
{
    rade_text_generate_tx_string(t->text, call, len);
    t->has_text = 1;
}

int hl2rade_v2_callsign_symbols(const char *call, int len, float *symbols, int n)
{
    rade_text_t text = rade_text_create();
    int i;
    if (text == NULL)
        return 0;
    rade_text_generate_tx_string(text, call, len);
    for (i = 0; i < n; i++)
        symbols[i] = rade_text_tx_next_symbol(text);
    rade_text_destroy(text);
    return n;
}
