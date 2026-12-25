// What a packet decoder is set to: its modem and its TNC's settings, with the defaults they have always had; the modems,
// by the number the receiver knows them by; and the dials packet is on, on HF.

export interface PacketModemInfo {
  id: string;
  name: string;
  /** What the signal takes up, Hz (ARDOP packet's is its data mode's: ARDOP_MODES). */
  width: number;
  kind: 'afsk' | 'psk' | 'fsk';
  /** Where it's used. */
  on: 'hf' | 'wide' | 'fm';
}

/** In the receiver's order: its number is its place here (packet::Modem). */
export const PACKET_MODEMS = [
  { id: 'afsk300', name: 'AFSK 300', width: 500, kind: 'afsk', on: 'hf' },
  { id: 'afsk1200', name: 'AFSK 1200', width: 1600, kind: 'afsk', on: 'wide' },
  { id: 'afsk600', name: 'AFSK 600', width: 900, kind: 'afsk', on: 'hf' },
  { id: 'afsk2400', name: 'AFSK 2400', width: 2800, kind: 'afsk', on: 'wide' },
  { id: 'bpsk1200', name: 'BPSK 1200', width: 2500, kind: 'psk', on: 'wide' },
  { id: 'bpsk600', name: 'BPSK 600', width: 1250, kind: 'psk', on: 'hf' },
  { id: 'bpsk300', name: 'BPSK 300', width: 625, kind: 'psk', on: 'hf' },
  { id: 'bpsk2400', name: 'BPSK 2400', width: 2800, kind: 'psk', on: 'wide' },
  { id: 'qpsk4800', name: 'QPSK 4800', width: 2800, kind: 'psk', on: 'wide' },
  { id: 'qpsk3600', name: 'QPSK 3600', width: 2800, kind: 'psk', on: 'wide' },
  { id: 'qpsk2400', name: 'QPSK 2400', width: 2500, kind: 'psk', on: 'wide' },
  { id: 'mpsk400', name: 'BPSK FEC 4×100', width: 850, kind: 'psk', on: 'hf' },
  { id: 'v26a2400', name: 'QPSK V.26A 2400', width: 2500, kind: 'psk', on: 'wide' },
  { id: '8psk4800', name: '8PSK V.27 4800', width: 2800, kind: 'psk', on: 'wide' },
  { id: 'v26b2400', name: 'QPSK V.26B 2400', width: 2500, kind: 'psk', on: 'wide' },
  { id: 'ardop', name: 'ARDOP packet', width: 500, kind: 'psk', on: 'hf' },
  { id: 'qpsk600', name: 'QPSK V.26A 600', width: 625, kind: 'psk', on: 'hf' },
  { id: '8psk900', name: '8PSK 900', width: 625, kind: 'psk', on: 'hf' },
  { id: 'ruh4800', name: 'G3RUH 4800', width: 0, kind: 'fsk', on: 'fm' },
  { id: 'ruh9600', name: 'G3RUH 9600', width: 0, kind: 'fsk', on: 'fm' },
] as const satisfies readonly PacketModemInfo[];
export type PacketModemId = (typeof PACKET_MODEMS)[number]['id'];

export const packetModem = (id: PacketModemId): PacketModemInfo => PACKET_MODEMS.find((m) => m.id === id) ?? PACKET_MODEMS[0];
export const packetNumber = (id: PacketModemId): number => Math.max(0, PACKET_MODEMS.findIndex((m) => m.id === id));
/** The G3RUH modems: an FM receiver's flat audio, no centre to choose. */
export const packetFm = (id: PacketModemId): boolean => packetModem(id).on === 'fm';
/** The audio a modem is read from, Hz. */
export const packetRate = (id: PacketModemId): number => (packetFm(id) ? 48000 : 12000);
/** Which modems have FX.25 (not the QPSK and 8PSK ones) and IL2P: the FEC and ARDOP ones correct errors in their own way. */
export const packetFx25 = (id: PacketModemId): boolean => packetModem(id).kind !== 'psk' || id.startsWith('bpsk');
export const packetIl2p = (id: PacketModemId): boolean => id !== 'mpsk400' && id !== 'ardop';
/** Where a modem's signal always is, Hz (ARDOP packet's); null: where it's put. */
export const packetFixed = (id: PacketModemId): number | null => (id === 'ardop' ? 1500 : null);
/** The signal's middle, Hz. */
export const packetMid = (o: PacketOpts): number => packetFixed(o.modem) ?? o.hz;
/** The FM filter a G3RUH modem wants, Hz each side: its deviation and its data, and some for being off tune. */
export const packetFmHalf = (id: PacketModemId): number => (id === 'ruh9600' ? 10000 : 7000);

/** ARDOP packet's data modes, by number, and what each takes up, Hz. */
export const ARDOP_MODES: { name: string; width: number }[] = [
  { name: '4PSK/200', width: 200 },
  { name: '4FSK/500', width: 500 },
  { name: '4PSK/500', width: 500 },
  { name: '8PSK/500', width: 500 },
  { name: '16QAM/500', width: 500 },
  { name: '4FSK/1000', width: 1000 },
  { name: '4PSK/1000', width: 1000 },
  { name: '8PSK/1000', width: 1000 },
  { name: '16QAM/1000', width: 1000 },
  { name: '4FSK/2000', width: 2000 },
  { name: '4PSK/2000', width: 2500 },
  { name: '8PSK/2000', width: 2500 },
  { name: '16QAM/2000', width: 2500 },
];

export interface PacketOpts {
  modem: PacketModemId;
  /** The signal's middle in the audio, Hz: where it listens, and sends. */
  hz: number;
  /** Extra receivers each side of the middle, and how far apart, Hz: for stations off frequency. */
  pairs: number;
  pairHz: number;
  /** Treble lifted ahead of the receiver: none, 6 or 12 dB an octave, or all three at once. */
  emphasis: 'none' | '6' | '12' | 'all';
  /** A frame that fails its check tried again with each doubtful bit turned over. */
  bitRecovery: boolean;
  fx25: 'off' | 'receive' | 'both';
  il2p: 'off' | 'receive' | 'both' | 'only';
  il2pCrc: boolean;
  /** A frame whose IL2P CRC is wrong kept all the same. */
  il2pKeep: boolean;
  /** How strong a signal makes the channel busy: lower, sooner. */
  dcd: number;
  /** Before the first frame, after the last, and between two looks at the channel, ms. */
  txdelay: number;
  txtail: number;
  slottime: number;
  /** 1–255: how readily it sends at each clear slot. */
  persist: number;
  /** ARDOP packet's data mode (ARDOP_MODES). */
  ardopMode: number;
  /** AFSK: the high tone sent louder than the low one, dB. */
  hiTone: number;
  /** The level sent at, from the transmitter's drive, dB. */
  level: number;
}

export const PACKET_DEFAULT: PacketOpts = {
  modem: 'afsk300',
  hz: 1700,
  pairs: 0,
  pairHz: 30,
  emphasis: 'none',
  bitRecovery: false,
  fx25: 'receive',
  il2p: 'off',
  il2pCrc: false,
  il2pKeep: false,
  dcd: 40,
  txdelay: 250,
  txtail: 50,
  slottime: 100,
  persist: 128,
  ardopMode: 0,
  hiTone: 0,
  level: 0,
};
export const PACKET_FX25 = ['off', 'receive', 'both'] as const;
export const PACKET_IL2P = ['off', 'receive', 'both', 'only'] as const;
export const PACKET_EMPHASES = ['none', '6', '12', 'all'] as const;

/** What each number may be: least, most. */
export const PACKET_RANGE = {
  hz: [300, 3300],
  pairs: [0, 8],
  pairHz: [5, 200],
  dcd: [1, 200],
  txdelay: [0, 5000],
  txtail: [0, 1000],
  slottime: [10, 2000],
  persist: [1, 255],
  ardopMode: [0, ARDOP_MODES.length - 1],
  hiTone: [0, 12],
  level: [-30, 0],
} as const satisfies Partial<Record<keyof PacketOpts, readonly [number, number]>>;

/** Modem and place, IL2P and FX.25, and level: out in the window. The rest is behind More. */
export const PACKET_MORE = ['pairs', 'pairHz', 'emphasis', 'bitRecovery', 'il2pKeep', 'dcd', 'txdelay', 'txtail', 'slottime', 'persist', 'hiTone'] as const satisfies readonly (keyof PacketOpts)[];

/** Packet options as kept, made sane. */
export function cleanPacket(v: unknown): PacketOpts {
  const o = (v && typeof v === 'object' ? v : {}) as Record<string, unknown>;
  const d = PACKET_DEFAULT;
  const num = (k: keyof typeof PACKET_RANGE) => {
    const x = o[k];
    const [lo, hi] = PACKET_RANGE[k];
    return typeof x === 'number' && Number.isFinite(x) ? Math.min(hi, Math.max(lo, Math.round(x))) : d[k];
  };
  const one = <T extends string>(k: keyof PacketOpts, set: readonly T[], dflt: T): T => set.find((s) => s === o[k]) ?? dflt;
  const yes = (k: 'bitRecovery' | 'il2pCrc' | 'il2pKeep') => (typeof o[k] === 'boolean' ? o[k] : d[k]);
  return {
    modem: PACKET_MODEMS.find((m) => m.id === o.modem)?.id ?? d.modem,
    hz: num('hz'),
    pairs: num('pairs'),
    pairHz: num('pairHz'),
    emphasis: one('emphasis', PACKET_EMPHASES, d.emphasis),
    bitRecovery: yes('bitRecovery'),
    fx25: one('fx25', PACKET_FX25, d.fx25),
    il2p: one('il2p', PACKET_IL2P, d.il2p),
    il2pCrc: yes('il2pCrc'),
    il2pKeep: yes('il2pKeep'),
    dcd: num('dcd'),
    txdelay: num('txdelay'),
    txtail: num('txtail'),
    slottime: num('slottime'),
    persist: num('persist'),
    ardopMode: num('ardopMode'),
    hiTone: num('hiTone'),
    level: num('level'),
  };
}

/** The signal in the audio, lowest and highest Hz; null: the whole of an FM channel. */
export function packetSpan(o: PacketOpts): [number, number] | null {
  if (packetFm(o.modem)) return null;
  // (ARDOP packet's header goes out 500 Hz wide, whatever its data)
  const w = o.modem === 'ardop' ? Math.max(500, ARDOP_MODES[o.ardopMode]!.width) : packetModem(o.modem).width;
  const mid = packetMid(o);
  return [mid - w / 2, mid + w / 2];
}

/** Another modem: where it was, or in the middle if it wouldn't fit there. */
export function withModem(o: PacketOpts, modem: PacketModemId): PacketOpts {
  const n = { ...o, modem };
  const s = packetSpan(n);
  return s && (s[0] < 100 || s[1] > 3400) ? { ...n, hz: PACKET_DEFAULT.hz } : n;
}

/** A modem and its error correction as they go together on HF, for a frequency of one's own: nothing's retuned. */
export interface PacketSetup {
  id: string;
  name: string;
  /** What it's for, for its tooltip. */
  what: string;
  set: Pick<PacketOpts, 'modem' | 'fx25' | 'il2p' | 'il2pCrc'>;
}
const IL2PC = { fx25: 'receive', il2p: 'both', il2pCrc: true } as const;
/** Those that packet stations' TNCs have for HF (looked up in December 2026): the usual one, and the ones in IL2P with
 * its CRC. AX.25 is read in all of them. (Their 600 bps QPSK isn't here: nothing says that QPSK V.26A 600 is the same.) */
export const PACKET_SETUPS: PacketSetup[] = [
  { id: 'std', name: 'Standard: AFSK 300', what: 'what nearly every station on HF has', set: { modem: 'afsk300', fx25: 'receive', il2p: 'off', il2pCrc: false } },
  { id: 'afsk300', name: 'AFSK 300 IL2P', what: 'Europe’s network on 40 m: the usual signal, errors corrected', set: { modem: 'afsk300', ...IL2PC } },
  { id: 'bpsk300', name: 'BPSK 300 IL2P', what: 'the best for weak signals, as wide as the usual one. TNCs have its tone at 1500 Hz', set: { modem: 'bpsk300', ...IL2PC } },
  { id: 'bpsk1200', name: 'BPSK 1200 IL2P', what: 'faster, 2.4 kHz wide: a good path, where the band has room. TNCs have its tone at 1500 Hz', set: { modem: 'bpsk1200', ...IL2PC } },
  { id: 'qpsk2400', name: 'QPSK 2400 IL2P', what: 'fastest, 2.4 kHz wide: a strong, steady signal, and both stations on the same sideband. TNCs have its tone at 1500 Hz', set: { modem: 'v26a2400', ...IL2PC } },
];
/** The setup these settings are, if any. */
export const onPacketSetup = (o: PacketOpts): PacketSetup | null =>
  PACKET_SETUPS.find(({ set: s }) => s.modem === o.modem && s.fx25 === o.fx25 && s.il2p === o.il2p && (s.il2p === 'off' || s.il2pCrc === o.il2pCrc)) ?? null;

/** A dial packet is on: its sideband, and what it's set to there. */
export interface PacketDial {
  hz: number;
  lsb: boolean;
  /** Who's there, for its tooltip. */
  who: string;
  /** On its button in the Decode menu. */
  name: string;
  set: Pick<PacketOpts, 'modem' | 'hz' | 'fx25' | 'il2p' | 'il2pCrc'>;
}
const AX25 = { modem: 'afsk300', hz: 1700, fx25: 'receive', il2p: 'off', il2pCrc: false } as const;
/** The dials in use on HF, 300 Bd all of them (looked up in December 2026): those that more than one source, or the
 * station that runs there, gives alike. The signals: 3.5921, 7.0503, 7.1023, 10.1493 and 14.1033 MHz. */
export const PACKET_DIALS: PacketDial[] = [
  { hz: 3.5911e6, lsb: false, name: '80', who: 'Europe’s network, mostly at night', set: { ...AX25, hz: 1000 } },
  { hz: 7.04945e6, lsb: false, name: '40 EU', who: 'Europe’s network, in IL2P', set: { ...AX25, hz: 850, il2p: 'both', il2pCrc: true } },
  { hz: 7.104e6, lsb: true, name: '40 US', who: 'the Americas’ keyboard and mailbox network (Net 40)', set: AX25 },
  { hz: 10.1476e6, lsb: false, name: '30 APRS', who: 'HF APRS: positions, weather and messages', set: AX25 },
  { hz: 14.105e6, lsb: true, name: '20', who: 'Network 105: keyboards and mailboxes, worldwide', set: AX25 },
];
/** The packet dial the frequency is on (within 500 Hz), if any. */
export const onPacketDial = (hz: number): PacketDial | null => PACKET_DIALS.find((d) => Math.abs(d.hz - hz) <= 500) ?? null;
