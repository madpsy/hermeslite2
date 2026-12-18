/* hl2trx's: FreeDV's V2 callsign coding (vendor/freedv_v2, its radev2-dev branch) renamed, so it can be linked beside
 * the V1 coding (vendor/freedv), which has the same function names and some of the same type names with other
 * layouts. Included first in every file of freedv_v2 and wherever its rade_text.h is (c/hl2rade_v2.c, the page's
 * receiver). Types are renamed as well as functions: C++ names its methods by their class. */
#ifndef HL2RADE_TEXT_V2_RENAME_H
#define HL2RADE_TEXT_V2_RENAME_H
#define rade_text_create hl2rade_v2_text_create
#define rade_text_destroy hl2rade_v2_text_destroy
#define rade_text_generate_tx_string hl2rade_v2_text_generate_tx_string
#define rade_text_tx_next_symbol hl2rade_v2_text_tx_next_symbol
#define rade_text_set_rx_callback hl2rade_v2_text_set_rx_callback
#define rade_text_rx_symbol hl2rade_v2_text_rx_symbol
#define rade_text_enable_stats_output hl2rade_v2_text_enable_stats_output
#define rade_text_rx_reset hl2rade_v2_text_rx_reset
#define rade_text_enable_rx_combining hl2rade_v2_text_enable_rx_combining
#define rade_text_enable_rx_combine_confirm hl2rade_v2_text_enable_rx_combine_confirm
#define ldpc_encode hl2rade_v2_ldpc_encode
#define ldpc_decode hl2rade_v2_ldpc_decode
#define ldpc_linear_log_map hl2rade_v2_ldpc_linear_log_map
#define LDPCCode Hl2radeV2LDPCCode
#define LDPCDecodeResult Hl2radeV2LDPCDecodeResult
#define LDPCDecodeResultN Hl2radeV2LDPCDecodeResultN
#define RadeTextImpl Hl2radeV2RadeTextImpl
#define RadeTextSlipTracker Hl2radeV2RadeTextSlipTracker
#define RadeTextBlockFields Hl2radeV2RadeTextBlockFields
#define RadeTextLDPC Hl2radeV2RadeTextLDPC
#endif
