/* The RADE V2 receiver for hl2trx's page, built to WebAssembly by build.sh (rade2.mjs, rade2.wasm), as hl2rade_rx.c is
 * V1's and with the same functions: the pinned rade_c's V2 receiver and the speech decoder, and FreeDV's V2 callsign
 * decoding (freedv-backend's radev2-dev branch), driven as FreeDV's V2 receive step drives them (that branch's
 * RADEReceiveStep): 8 kHz real samples in, scaled as it scales them, rade_nin() of them to each rade_rx(), its
 * features to the speech decoder 36 floats at a time, 16 kHz speech out; the data symbol of each frame decoded to the
 * callsign decoder, which reads the callsign streamed through the over (its position lost with the sync: it starts
 * again); then Opus's bandwidth extension as in hl2rade_rx.c. FreeDV's frequency-offset mixer isn't here, as in V1's.
 *
 * Its own: the mistune (which way the signal is off by a whole carrier, which the receiver can't follow) and the
 * transmitter's clock offset. */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "config.h"
#include "rade_api.h"
#include "rade_rx_v2.h"
#include "rade_speech.h"
#include "rade_text.h"

#define HL2RADE_RX_IN_MAX 8000 /* samples a call takes: 1 s */
#define CALL_MAX 32            /* V2's callsign coding: up to four blocks of eight */

/* Opus's assertions (ENABLE_HARDENING), as Opus's own celt.c has it. */
void celt_fatal(const char *str, const char *file, int line)
{
    fprintf(stderr, "Fatal (internal) error in %s, line %d: %s\n", file, line, str);
    abort();
}

typedef struct hl2rade_rx {
    rade_rx_v2_state rx;
    rade_speech_dec *speech;
    rade_text_t text;
    rade_bwe *bwe;
    int bwe_on;
    int16_t bwe_in[RADE_BWE_MAX_FRAME_SAMPLES];
    int nbwe;
    int nin_max, nf;
    int sync;
    float in[HL2RADE_RX_IN_MAX];
    float *fifo;
    int nfifo;
    RADE_COMP *cin;
    float *features;
    float pending[RADE_SPEECH_NB_FEATURES];
    int npending;
    float *out;
    int out_max;
    int eoos, calls;
    char call[CALL_MAX + 1];
} hl2rade_rx;

static void on_text(rade_text_t t, const char *txt, int len, void *state)
{
    hl2rade_rx *r = (hl2rade_rx *)state;
    (void)t;
    if (len > CALL_MAX)
        len = CALL_MAX;
    memcpy(r->call, txt, len);
    r->call[len] = 0;
    r->calls++;
}

void hl2rade_rx_close(hl2rade_rx *r);

/* rade_open(RADE_MODE_V2)'s receiver: its band-pass filter on, quiet (RADE_VERBOSE_0). */
static int init_rx(hl2rade_rx *r)
{
    if (rade_rx_v2_init(&r->rx, 1) != 0)
        return -1;
    r->rx.verbose = 0;
    return 0;
}

hl2rade_rx *hl2rade_rx_open(void)
{
    hl2rade_rx *r = (hl2rade_rx *)calloc(1, sizeof(*r));
    if (r == NULL)
        return NULL;
    if (init_rx(r) != 0) {
        free(r);
        return NULL;
    }
    r->nin_max = rade_rx_v2_nin_max();
    r->nf = rade_rx_v2_n_features_out();
    /* Speech out: six samples for each sample in (4 frames of 160 at 16 kHz from each 320 at 8 kHz, three times that
     * at 48 kHz) and rade_nin() can be a little short of a symbol: room for twice as much. */
    r->out_max = 12 * (HL2RADE_RX_IN_MAX + r->nin_max);
    r->fifo = (float *)malloc(sizeof(float) * (HL2RADE_RX_IN_MAX + r->nin_max));
    r->cin = (RADE_COMP *)malloc(sizeof(RADE_COMP) * r->nin_max);
    r->features = (float *)malloc(sizeof(float) * r->nf);
    r->out = (float *)malloc(sizeof(float) * r->out_max);
    r->speech = rade_speech_dec_open();
    r->text = rade_text_create();
    r->bwe = rade_bwe_open();
    r->bwe_on = 1;
    if (!r->fifo || !r->cin || !r->features || !r->out || !r->speech || !r->text || !r->bwe) {
        hl2rade_rx_close(r);
        return NULL;
    }
    rade_text_set_rx_callback(r->text, on_text, r);
    return r;
}

void hl2rade_rx_close(hl2rade_rx *r)
{
    if (r == NULL)
        return;
    if (r->speech)
        rade_speech_dec_close(r->speech);
    if (r->text)
        rade_text_destroy(r->text);
    rade_bwe_close(r->bwe);
    free(r->fifo);
    free(r->cin);
    free(r->features);
    free(r->out);
    free(r);
}

float *hl2rade_rx_in(hl2rade_rx *r) { return r->in; }
float *hl2rade_rx_out(hl2rade_rx *r) { return r->out; }
int hl2rade_rx_in_max(void) { return HL2RADE_RX_IN_MAX; }

/* Samples the next rade_rx() takes (rade_nin), less those already waiting: feeding exactly this many makes one call. */
int hl2rade_rx_nin(hl2rade_rx *r)
{
    int n = rade_rx_v2_nin(&r->rx) - r->nfifo;
    return n > 0 ? n : 0;
}

/* One frame of features to speech, as hl2rade_rx.c's. */
static int speech_frame(hl2rade_rx *r, float *o, int room)
{
    float pcm[RADE_SPEECH_FRAME_SAMPLES];
    int k, n = 0;
    rade_speech_dec_frame(r->speech, r->pending, pcm);
    if (!r->bwe_on) {
        if (room < RADE_SPEECH_FRAME_SAMPLES)
            return 0;
        for (k = 0; k < RADE_SPEECH_FRAME_SAMPLES; k++)
            o[k] = pcm[k] > 1.f ? 1.f : (pcm[k] < -1.f ? -1.f : pcm[k]);
        return RADE_SPEECH_FRAME_SAMPLES;
    }
    for (k = 0; k < RADE_SPEECH_FRAME_SAMPLES; k++) {
        float v = 32768.f * pcm[k];
        r->bwe_in[r->nbwe++] = (int16_t)floor(.5 + (v > 32767.f ? 32767.f : (v < -32767.f ? -32767.f : v)));
        if (r->nbwe == RADE_BWE_MAX_FRAME_SAMPLES) {
            int16_t x[RADE_BWE_MAX_FRAME_SAMPLES * RADE_BWE_OUTPUT_PER_INPUT];
            int m = rade_bwe_process(r->bwe, r->bwe_in, RADE_BWE_MAX_FRAME_SAMPLES, x), j;
            r->nbwe = 0;
            for (j = 0; j < m && n < room; j++)
                o[n++] = x[j] / 32768.f;
        }
    }
    return n;
}

/* `n` samples at hl2rade_rx_in() in: returns how many speech samples are at hl2rade_rx_out(). */
int hl2rade_rx_process(hl2rade_rx *r, int n)
{
    int nout = 0, at = 0, sync;
    if (n < 0)
        n = 0;
    if (n > HL2RADE_RX_IN_MAX)
        n = HL2RADE_RX_IN_MAX;
    memcpy(r->fifo + r->nfifo, r->in, sizeof(float) * n);
    r->nfifo += n;
    for (;;) {
        int nin = rade_rx_v2_nin(&r->rx), ret, i;
        if (r->nfifo - at < nin)
            break;
        /* FreeDV's V2 step: its 16-bit samples times 2 / RADE_INT16_SCALE (full scale 1 here is its 32767). */
        for (i = 0; i < nin; i++) {
            r->cin[i].real = r->fifo[at + i] * (32767.f * 2.0f / RADE_INT16_SCALE);
            r->cin[i].imag = 0;
        }
        at += nin;
        ret = rade_rx_v2_process(&r->rx, r->features, r->cin);
        /* (the data symbol only with features: rade_rx() > 0) */
        if (ret & 0x1)
            rade_text_rx_symbol(r->text, rade_rx_v2_get_data_symbol(&r->rx));
        if (ret & 0x2) {
            r->eoos++;
        } else if (ret & 0x1) {
            for (i = 0; i < r->nf; i++) {
                r->pending[r->npending++] = r->features[i];
                if (r->npending == RADE_SPEECH_NB_FEATURES) {
                    r->npending = 0;
                    nout += speech_frame(r, r->out + nout, r->out_max - nout);
                }
            }
        }
    }
    memmove(r->fifo, r->fifo + at, sizeof(float) * (r->nfifo - at));
    r->nfifo -= at;
    /* (sync lost: where it was in the transmitter's callsign cycle is lost with it) */
    sync = r->rx.state == RADE_RX_V2_SYNC;
    if (r->sync && !sync)
        rade_text_rx_reset(r->text);
    r->sync = sync;
    return nout;
}

int hl2rade_rx_sync(hl2rade_rx *r) { return r->rx.state == RADE_RX_V2_SYNC; }
float hl2rade_rx_snr(hl2rade_rx *r) { return r->rx.snr_est_dB; }
float hl2rade_rx_freq_offset(hl2rade_rx *r) { return r->rx.freq_offset; }
/* End-of-over frames seen (V2's carry no callsign), and callsigns read from the stream: counts. */
int hl2rade_rx_eoos(hl2rade_rx *r) { return r->eoos; }
int hl2rade_rx_calls(hl2rade_rx *r) { return r->calls; }
const char *hl2rade_rx_callsign(hl2rade_rx *r) { return r->call; }
/* V2's: +1 the signal a carrier or more too high (tune up), -1 too low, 0 neither or not known (rade_mistune). */
int hl2rade_rx_mistune(hl2rade_rx *r) { return rade_rx_v2_mistune(&r->rx); }
/* The transmitter's sample clock against ours, ppm (rade_clock_offset_ppm). */
float hl2rade_rx_clock_ppm(hl2rade_rx *r) { return rade_rx_v2_clock_offset_ppm(&r->rx); }

void hl2rade_rx_set_bwe(hl2rade_rx *r, int on)
{
    if (!on == !r->bwe_on)
        return;
    r->bwe_on = on != 0;
    r->nbwe = 0;
    rade_bwe_reset(r->bwe);
}
int hl2rade_rx_out_rate(hl2rade_rx *r) { return r->bwe_on ? RADE_BWE_OUTPUT_SAMPLE_RATE : RADE_BWE_INPUT_SAMPLE_RATE; }

/* Back to looking for a signal, as when the receiver is retuned (FreeDV's reset(): the callsign's state too). V2's
 * receiver has no reset of its own: it starts again as rade_open() starts it. */
void hl2rade_rx_reset(hl2rade_rx *r)
{
    init_rx(r);
    r->sync = 0;
    rade_speech_dec_reset(r->speech);
    rade_bwe_reset(r->bwe);
    rade_text_rx_reset(r->text);
    r->nbwe = 0;
    r->nfifo = 0;
    r->npending = 0;
}
