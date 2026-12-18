// RADE's sideband, as FreeDV's. V1 as FreeDV 2 sends it, the amateur SSB convention: LSB below 10 MHz (but 60 m,
// 5.25-5.45 MHz, USB) and USB above. V2 as FreeDV 3 sends every digital mode: USB everywhere (its calling
// frequencies below 10 MHz 3 kHz lower, the same passband: `dials.ts`). A receiver in RADE carries it in its
// passband's sign, as SSB does (below the carrier: LSB, which the server then demodulates); every receiver change
// passes through `sided`, which puts the passband on the side its RF dial calls for, whatever built it (a filter
// width, CAT, a spot, a controller, crossing 10 MHz while tuning). A station gone to from FreeDV Reporter's list
// that says its sideband is heard on that side (`follow`), as FreeDV 3 does. The operator may choose a side instead
// (USB or LSB, not auto): every receiver in RADE on it, whatever the rule or a station says.

import { Mode, type ClientMessage, type ReceiverParams } from '../../wire/gen/control_pb';

/** Whether RADE goes on the lower sideband at this RF dial (Hz): V1 below 10 MHz but 60 m; V2 never. */
export function radeLsb(rfHz: number, version: 1 | 2 = 1): boolean {
  return version === 1 && rfHz < 10e6 && !(rfHz >= 5.25e6 && rfHz <= 5.45e6);
}

/** A station gone to that said which sideband it's on (FreeDV Reporter): that receiver on that side while it stays
 *  near (an offset centred, a nudge), as FreeDV 3 follows a station's; tuned away, forgotten. */
let followed: { rx: number; rfHz: number; lsb: boolean } | null = null;
/** How far the dial may move and still be on the station followed (Hz). */
export const FOLLOW_HZ = 200;

/** The receiver going to a station on `sideband` ("USB", "LSB"; anything else: the usual side there). */
export function follow(rx: number, rfHz: number, sideband: string): void {
  followed = sideband === 'USB' || sideband === 'LSB' ? { rx, rfHz, lsb: sideband === 'LSB' } : null;
}

/** The operator's choice: auto (the rule, or a station's side), or always one side. */
export type Side = 'auto' | 'usb' | 'lsb';

/** The side a receiver in RADE goes on at this RF dial: the operator's when they chose one; else a station's it
 *  followed while near it, else the version's rule. Moved away, the station's forgotten. */
export function lsbFor(rx: number | undefined, rfHz: number, version: 1 | 2, side: Side = 'auto'): boolean {
  if (side !== 'auto') return side === 'lsb';
  if (followed && rx === followed.rx) {
    if (Math.abs(rfHz - followed.rfHz) <= FOLLOW_HZ) return followed.lsb;
    followed = null;
  }
  return radeLsb(rfHz, version);
}

/** The passband (offsets from the carrier) on the side `lsb` says: mirrored when it's on the other. */
export function onSide(lo: number, hi: number, lsb: boolean): [number, number] {
  return hi <= 0 === lsb ? [lo, hi] : [-hi, -lo];
}

/** A receiver change with a RADE receiver's passband on its side (the message as it was when there's nothing to
 *  change). `current`: the receiver's parameters as they are; `rf`: an HL2 frequency as the RF dial (a
 *  transverter's); `version`: the RADE in use. */
export function sided(m: ClientMessage['msg'], current: (rx: number) => ReceiverParams | undefined, rf: (hz: number) => number, version: 1 | 2 = 1, side: Side = 'auto'): ClientMessage['msg'] {
  if (m.case !== 'receiverUpdate' && m.case !== 'receiverCreate') return m;
  const p = m.value.params;
  if (!p) return m;
  const cur = m.case === 'receiverUpdate' ? current(m.value.receiverId) : undefined;
  if ((p.mode ?? cur?.mode) !== Mode.RADE) return m;
  const freq = p.freqMhz ?? cur?.freqMhz;
  const lo = p.lowHz ?? cur?.lowHz;
  const hi = p.highHz ?? cur?.highHz;
  if (freq === undefined || lo === undefined || hi === undefined) return m;
  const rx = m.case === 'receiverUpdate' ? m.value.receiverId : undefined;
  const [l, h] = onSide(lo, hi, lsbFor(rx, rf(Number(freq) / 1000), version, side));
  if (l === lo && h === hi) return m;
  return { ...m, value: { ...m.value, params: { ...p, lowHz: l, highHz: h } } } as ClientMessage['msg'];
}
