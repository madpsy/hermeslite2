/* hl2trx's, private to c/: the RADE V2 transmitter behind hl2rade.h's functions (c/hl2rade.c chooses). Its own file
 * because FreeDV's V2 callsign coding has a rade_text.h of its own, which can't be included where V1's is. */
#ifndef HL2RADE_V2_H
#define HL2RADE_V2_H

typedef struct hl2rade_v2 hl2rade_v2;

/* A V2 transmitter (its encoder's weights from `weights`, rade_v2_enc.bin, under the same terms as hl2rade_tx_open's),
 * as rade_open(RADE_MODE_V2) makes it: the SSB band-pass filter on, as the model was trained. NULL on failure. */
hl2rade_v2 *hl2rade_v2_open(const void *weights, int len);
void hl2rade_v2_close(hl2rade_v2 *t);
int hl2rade_v2_n_features(void);
int hl2rade_v2_n_tx_out(void);
int hl2rade_v2_n_eoo_out(void);
/* One modem frame, its data symbol the callsign's next bit (FreeDV's transmit step: rade_text_tx_next_symbol() before
 * every rade_tx()), or the encoder's own -1 while no callsign is set. */
int hl2rade_v2_frame(hl2rade_v2 *t, const float *features, float *iq);
int hl2rade_v2_eoo(hl2rade_v2 *t, float *iq);
/* The callsign streamed from now on, from its first bit (rade_text_generate_tx_string). */
void hl2rade_v2_set_callsign(hl2rade_v2 *t, const char *call, int len);
/* The first `n` data symbols a transmitter sends for `call` (for tests and checks: the transmitter's own is
 * untouched). 0 if there's no memory. */
int hl2rade_v2_callsign_symbols(const char *call, int len, float *symbols, int n);

#endif
