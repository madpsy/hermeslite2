/* The RADE transmitter for hl2trx, V1 or V2: the pinned rade_c's transmitters and speech analysis, and FreeDV's callsign
 * codings, behind a small C interface for the Rust side (src/lib.rs). One hl2rade_tx is one transmitter of one version:
 * it is used from one thread at a time, and only hl2rade_tx_open() allocates. */
#ifndef HL2RADE_H
#define HL2RADE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define HL2RADE_SPEECH_RATE 16000 /* speech in */
#define HL2RADE_MODEM_RATE 8000   /* modem samples out (complex) */
#define HL2RADE_FRAME 160         /* speech samples per feature frame (10 ms) */
#define HL2RADE_NB_FEATURES 36    /* floats per feature frame */

#define HL2RADE_V1 1
#define HL2RADE_V2 2

typedef struct hl2rade_tx hl2rade_tx;

/* A transmitter of `version` (HL2RADE_V1, HL2RADE_V2) whose encoder takes its weights from `weights` (Opus's weights
 * blob, rade_v1_enc.bin or rade_v2_enc.bin), which must stay where it is, unchanged, for as long as the transmitter
 * lives, and be aligned to 8 bytes. NULL if the version isn't one, the blob isn't one or there's no memory. */
hl2rade_tx *hl2rade_tx_open(int version, const void *weights, int len);
void hl2rade_tx_close(hl2rade_tx *tx);

/* Features (floats) per modem frame, complex samples per modem frame, in the end-of-over frame, and end-of-over bits
 * (V2's end-of-over frame carries none: 0). */
int hl2rade_n_features(const hl2rade_tx *tx);
int hl2rade_n_tx_out(const hl2rade_tx *tx);
int hl2rade_n_eoo_out(const hl2rade_tx *tx);
int hl2rade_n_eoo_bits(const hl2rade_tx *tx);

/* 10 ms of 16 kHz speech to one frame of features (rade_speech_enc_frame). */
void hl2rade_speech_frame(hl2rade_tx *tx, const int16_t pcm[HL2RADE_FRAME], float features[HL2RADE_NB_FEATURES]);

/* One modem frame from hl2rade_n_features() floats (rade_tx): hl2rade_n_tx_out() complex samples, interleaved
 * (re, im) in `iq`. Returns how many complex samples. In V2 the frame's data symbol is the callsign's next bit. */
int hl2rade_tx_frame(hl2rade_tx *tx, const float *features, float *iq);

/* The end-of-over frame (rade_tx_eoo), carrying the bits hl2rade_set_eoo_bits() set: hl2rade_n_eoo_out() complex
 * samples in `iq`. Returns how many. */
int hl2rade_tx_eoo(hl2rade_tx *tx, float *iq);

/* The end-of-over frame's bits (rade_tx_set_eoo_bits): hl2rade_n_eoo_bits() floats, +1/-1. Nothing in V2. */
void hl2rade_set_eoo_bits(hl2rade_tx *tx, const float *bits);

/* V1: a callsign as FreeDV's programs put it in the end-of-over frame (rade_text_generate_tx_string): `bits` gets
 * hl2rade_n_eoo_bits() floats for hl2rade_set_eoo_bits(). At most 8 characters are sent (FreeDV's limit). Nothing in
 * V2. */
void hl2rade_callsign_bits(hl2rade_tx *tx, const char *call, int len, float *bits);

/* The callsign sent from now on: V1 in the end-of-over frame (hl2rade_callsign_bits(), hl2rade_set_eoo_bits()), V2
 * streamed a bit a modem frame from the next one, looping (FreeDV's V2 coding: at most 32 characters). */
void hl2rade_set_callsign(hl2rade_tx *tx, const char *call, int len);

/* V2: the first `n` data symbols (+1/-1) a transmitter streams for `call`, for tests and checks (the transmitter's own
 * callsign is untouched; this one allocates). Returns how many: 0 in V1. */
int hl2rade_callsign_symbols(const hl2rade_tx *tx, const char *call, int len, float *symbols, int n);

#ifdef __cplusplus
}
#endif

#endif
