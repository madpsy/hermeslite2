/* The RADE V1 receiver for hl2trx's page, built to WebAssembly by build.sh (rade.mjs, rade.wasm): the pinned rade_c's
 * receiver and speech decoder and FreeDV's callsign decoding, driven as FreeDV's receive step drives them
 * (freedv-backend's RADEReceiveStep): 8 kHz real samples in, rade_nin() of them to each rade_rx(), its features to the
 * speech decoder 36 floats (one 10 ms frame) at a time, 16 kHz speech out; an end-of-over frame's bits to the callsign
 * decoder; then, as FreeDV's next step (BandwidthExpandStep) does, Opus's bandwidth extension (OSCE's BBWENet):
 * 48 kHz speech, its top octave made by the network. FreeDV's frequency-offset mixer isn't here: the page moves the dial instead,
 * and at no offset the mixer leaves the samples as they are.
 *
 * Use from JavaScript: open; then for each block, write up to HL2RADE_RX_IN_MAX samples (full scale 1) at
 * hl2rade_rx_in(), call hl2rade_rx_process() with how many, and read that many floats of speech (full scale 1, at
 * hl2rade_rx_out_rate(): 48 kHz, or 16 kHz with the bandwidth extension off) at hl2rade_rx_out(). The state (sync,
 * SNR, offset, end-of-over frames seen, the last callsign) is read after. */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "config.h"
#include "rade_rx.h"
#include "rade_speech.h"
#include "rade_text.h"

#define HL2RADE_RX_IN_MAX 8000 /* samples a call takes: 1 s */
#define CALL_MAX 16

/* Opus's assertions (ENABLE_HARDENING), as Opus's own celt.c has it. */
void celt_fatal(const char *str, const char *file, int line)
{
    fprintf(stderr, "Fatal (internal) error in %s, line %d: %s\n", file, line, str);
    abort();
}

typedef struct hl2rade_rx {
    rade_rx_state rx;
    rade_speech_dec *speech;
    rade_text_t text;
    rade_bwe *bwe;
    int bwe_on;
    /* speech for the bandwidth extension not yet a whole frame of it (FreeDV's inputSampleFifo_) */
    int16_t bwe_in[RADE_BWE_MAX_FRAME_SAMPLES];
    int nbwe;
    int nin_max, nf, nbits;
    float in[HL2RADE_RX_IN_MAX];
    /* samples not yet a rade_nin()'s worth */
    float *fifo;
    int nfifo;
    RADE_COMP *cin;
    float *features, *eoo;
    /* features not yet a whole speech frame (FreeDV's pendingFeatures) */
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

hl2rade_rx *hl2rade_rx_open(void)
{
    hl2rade_rx *r = (hl2rade_rx *)calloc(1, sizeof(*r));
    if (r == NULL)
        return NULL;
    /* rade_open()'s V1 receiver: bottleneck 3, auxiliary data, its band-pass filter on. */
    if (rade_rx_init(&r->rx, NULL, 3, 1, 1) != 0) {
        free(r);
        return NULL;
    }
    /* (quiet, as rade_open() makes it for RADE_VERBOSE_0) */
    r->rx.verbose = 0;
    r->nin_max = rade_rx_nin_max(&r->rx);
    r->nf = rade_rx_n_features_out(&r->rx);
    r->nbits = rade_rx_n_eoo_bits(&r->rx);
    /* Speech out: six samples for each sample in (12 frames of 160 at 16 kHz from each 960 at 8 kHz, three times that
     * at 48 kHz), and rade_nin() can be a little short of a frame: room for twice as much. */
    r->out_max = 12 * (HL2RADE_RX_IN_MAX + r->nin_max);
    r->fifo = (float *)malloc(sizeof(float) * (HL2RADE_RX_IN_MAX + r->nin_max));
    r->cin = (RADE_COMP *)malloc(sizeof(RADE_COMP) * r->nin_max);
    r->features = (float *)malloc(sizeof(float) * r->nf);
    r->eoo = (float *)malloc(sizeof(float) * r->nbits);
    r->out = (float *)malloc(sizeof(float) * r->out_max);
    r->speech = rade_speech_dec_open();
    r->text = rade_text_create();
    r->bwe = rade_bwe_open();
    r->bwe_on = 1;
    if (!r->fifo || !r->cin || !r->features || !r->eoo || !r->out || !r->speech || !r->text || !r->bwe) {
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
    free(r->eoo);
    free(r->out);
    free(r);
}

float *hl2rade_rx_in(hl2rade_rx *r) { return r->in; }
float *hl2rade_rx_out(hl2rade_rx *r) { return r->out; }
int hl2rade_rx_in_max(void) { return HL2RADE_RX_IN_MAX; }

/* Samples the next rade_rx() takes (rade_nin), less those already waiting: feeding exactly this many makes one call. */
int hl2rade_rx_nin(hl2rade_rx *r)
{
    int n = rade_rx_nin(&r->rx) - r->nfifo;
    return n > 0 ? n : 0;
}

/* One frame of features to speech at `o` (room for `room` floats): how many floats. As FreeDV: the frame decoded
 * (16 kHz) and clipped; with the bandwidth extension, rounded to 16 bits and expanded 320 samples at a time. */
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
    int nout = 0, at = 0;
    if (n < 0)
        n = 0;
    if (n > HL2RADE_RX_IN_MAX)
        n = HL2RADE_RX_IN_MAX;
    memcpy(r->fifo + r->nfifo, r->in, sizeof(float) * n);
    r->nfifo += n;
    for (;;) {
        int nin = rade_rx_nin(&r->rx), ret, i;
        if (r->nfifo - at < nin)
            break;
        for (i = 0; i < nin; i++) {
            r->cin[i].real = r->fifo[at + i];
            r->cin[i].imag = 0;
        }
        at += nin;
        ret = rade_rx_process(&r->rx, r->features, r->eoo, r->cin);
        if (ret & 0x2) {
            r->eoos++;
            rade_text_rx(r->text, r->eoo, r->nbits / 2);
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
    return nout;
}

int hl2rade_rx_sync(hl2rade_rx *r) { return rade_rx_sync(&r->rx); }
float hl2rade_rx_snr(hl2rade_rx *r) { return rade_rx_snrdB_3k_est(&r->rx); }
float hl2rade_rx_freq_offset(hl2rade_rx *r) { return rade_rx_freq_offset(&r->rx); }
/* End-of-over frames seen, and callsigns read from them (the decoder's check passed): counts, so a change says one came. */
int hl2rade_rx_eoos(hl2rade_rx *r) { return r->eoos; }
int hl2rade_rx_calls(hl2rade_rx *r) { return r->calls; }
const char *hl2rade_rx_callsign(hl2rade_rx *r) { return r->call; }

/* The bandwidth extension on (48 kHz out, as FreeDV; the default) or off (16 kHz out, for less work). */
void hl2rade_rx_set_bwe(hl2rade_rx *r, int on)
{
    if (!on == !r->bwe_on)
        return;
    r->bwe_on = on != 0;
    r->nbwe = 0;
    rade_bwe_reset(r->bwe);
}
int hl2rade_rx_out_rate(hl2rade_rx *r) { return r->bwe_on ? RADE_BWE_OUTPUT_SAMPLE_RATE : RADE_BWE_INPUT_SAMPLE_RATE; }

/* Back to looking for a signal, as when the receiver is retuned. */
void hl2rade_rx_reset(hl2rade_rx *r)
{
    rade_rx_reset(&r->rx);
    rade_speech_dec_reset(r->speech);
    rade_bwe_reset(r->bwe);
    r->nbwe = 0;
    r->nfifo = 0;
    r->npending = 0;
}
