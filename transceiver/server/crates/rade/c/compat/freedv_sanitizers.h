/* hl2trx's, not freedv-backend's: the annotations audio_spin_mutex.h expects, as nothing (FreeDV's own builds use them
 * only with its sanitizers). */
#ifndef HL2RADE_FREEDV_SANITIZERS_H
#define HL2RADE_FREEDV_SANITIZERS_H
#define FREEDV_NONBLOCKING
#define FREEDV_BEGIN_VERIFIED_SAFE
#define FREEDV_END_VERIFIED_SAFE
#define FREEDV_BEGIN_REALTIME_UNSAFE
#define FREEDV_END_REALTIME_UNSAFE
#endif
