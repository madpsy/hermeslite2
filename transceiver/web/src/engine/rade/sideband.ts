// RADE's sideband, as FreeDV's: the amateur SSB convention, LSB below 10 MHz (but 60 m, 5.25-5.45 MHz, USB) and
// USB above. A receiver in RADE carries it in its passband's sign, as SSB does (below the carrier: LSB, which the
// server then demodulates); every receiver change passes through `sided`, which puts the passband on the side its
// RF dial calls for, whatever built it (a filter width, CAT, a spot, a controller, crossing 10 MHz while tuning).

import { Mode, type ClientMessage, type ReceiverParams } from '../../wire/gen/control_pb';

/** Whether RADE goes on the lower sideband at this RF dial (Hz). */
export function radeLsb(rfHz: number): boolean {
  return rfHz < 10e6 && !(rfHz >= 5.25e6 && rfHz <= 5.45e6);
}

/** The passband (offsets from the carrier) on the side `lsb` says: mirrored when it's on the other. */
export function onSide(lo: number, hi: number, lsb: boolean): [number, number] {
  return hi <= 0 === lsb ? [lo, hi] : [-hi, -lo];
}

/** A receiver change with a RADE receiver's passband on its side (the message as it was when there's nothing to
 *  change). `current`: the receiver's parameters as they are; `rf`: an HL2 frequency as the RF dial (a
 *  transverter's). */
export function sided(m: ClientMessage['msg'], current: (rx: number) => ReceiverParams | undefined, rf: (hz: number) => number): ClientMessage['msg'] {
  if (m.case !== 'receiverUpdate' && m.case !== 'receiverCreate') return m;
  const p = m.value.params;
  if (!p) return m;
  const cur = m.case === 'receiverUpdate' ? current(m.value.receiverId) : undefined;
  if ((p.mode ?? cur?.mode) !== Mode.RADE) return m;
  const freq = p.freqMhz ?? cur?.freqMhz;
  const lo = p.lowHz ?? cur?.lowHz;
  const hi = p.highHz ?? cur?.highHz;
  if (freq === undefined || lo === undefined || hi === undefined) return m;
  const [l, h] = onSide(lo, hi, radeLsb(rf(Number(freq) / 1000)));
  if (l === lo && h === hi) return m;
  return { ...m, value: { ...m.value, params: { ...p, lowHz: l, highHz: h } } } as ClientMessage['msg'];
}
