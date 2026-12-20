// What a receiver's controls can do, by who demodulates it: this server (the radio, another HL2, a KiwiSDR (Offload)
// box sending raw I/Q) has every control; an UberSDR instance, or a box demodulating it itself (its web server,
// kweb), has what its demodulator has. What acts after the demodulator (NR, EQ, the APF, the CW decoder, the squelch,
// recording, decoders, the mixer) is always this server's.

import { Mode, RxAgc } from '../wire/gen/control_pb';
import { boxDemod, demodulatedElsewhere, type RxWhere } from './panes';

export interface Caps {
  /** Demodulated elsewhere (panes.demodulatedElsewhere): the notches, ANF, binaural and the adaptive filter aren't. */
  elsewhere: boolean;
  /** Which receiver it is, for a greyed control's title ("an UberSDR receiver"). */
  on: string;
  /** Who demodulates there ("the instance"). */
  by: string;
  /** The modes there (null: all). */
  modes: ReadonlySet<Mode> | null;
  /** The AGC speeds there (null: all). Off: a fixed gain. */
  agcs: ReadonlySet<RxAgc> | null;
  /** The widest filter, Hz (the whole passband). */
  maxWidthHz: number;
  /** The noise blanker; and its NB2 (and fill) too. */
  blanker: boolean;
  nb2: boolean;
  /** The AGC's settings taken there. */
  agcHang: boolean;
  agcRecovery: boolean;
  agcTarget: boolean;
  agcThreshold: boolean;
}

/** This server demodulates: everything. */
export const HERE: Caps = {
  elsewhere: false,
  on: '',
  by: 'this server',
  modes: null,
  agcs: null,
  maxWidthHz: Infinity,
  blanker: true,
  nb2: true,
  agcHang: true,
  agcRecovery: true,
  agcTarget: true,
  agcThreshold: true,
};

/** An UberSDR instance: every mode, its AGC taking only the hang and recovery (Off: its slowest, under a fixed gain). */
export const UBERSDR: Caps = {
  ...HERE,
  elsewhere: true,
  on: 'an UberSDR receiver',
  by: 'the instance',
  blanker: false,
  nb2: false,
  agcTarget: false,
  agcThreshold: false,
};

/** kweb's modes: USB, LSB, CW (either side: its "cw"), AM, SAM, FM (its nfm), IQ. */
export const KWEB_MODES: ReadonlySet<Mode> = new Set([Mode.USB, Mode.LSB, Mode.CWU, Mode.CWL, Mode.AM, Mode.SAM, Mode.FM, Mode.IQ]);

/** A KiwiSDR (Offload) box demodulating it itself (kweb): its modes, ±12 kHz (its audio is 24 kS/s), its AGC (slow,
 * fast, or a manual gain for Off; a threshold and hang) and its one noise blanker (with a strength). */
export const KIWI_BOX: Caps = {
  ...HERE,
  elsewhere: true,
  on: 'a KiwiSDR demodulating itself',
  by: 'the KiwiSDR',
  modes: KWEB_MODES,
  agcs: new Set([RxAgc.OFF, RxAgc.FAST, RxAgc.SLOW]),
  maxWidthHz: 24_000,
  nb2: false,
  agcRecovery: false,
  agcTarget: false,
};

export function capsOf(r: RxWhere | undefined): Caps {
  if (!demodulatedElsewhere(r)) return HERE;
  return boxDemod(r) ? KIWI_BOX : UBERSDR;
}

export const hasMode = (c: Caps, m: Mode) => !c.modes || c.modes.has(m);
export const hasAgc = (c: Caps, a: RxAgc) => !c.agcs || c.agcs.has(a);

/** Why a control acting ahead of the demodulator does nothing here. */
export const notHere = (c: Caps) => `Not on ${c.on}: this acts ahead of the demodulator, and ${c.by} demodulates`;

/** Why a mode isn't offered. */
export const noMode = (c: Caps, name: string) => `Not on ${c.on}: ${c.by} has no ${name}`;

/** Why an AGC speed isn't offered. */
export const noAgc = (c: Caps, name: string) => `Not on ${c.on}: ${c.by}’s AGC has no ${name.toLowerCase()} speed (slow, fast, or a manual gain for Off)`;
