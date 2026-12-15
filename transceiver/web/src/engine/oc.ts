// The OC pins (the I/O header's open-collector outputs; bit n = pin n + 1), as the server works them out: the
// filter board's low-pass for transmit, and for receive its filters for one band. A band's own pins replace them.

export const BANDS: [name: string, lo: number, hi: number][] = [
  ['160m', 1.8e6, 2.0e6],
  ['80m', 3.5e6, 4.0e6],
  ['60m', 5.25e6, 5.45e6],
  ['40m', 7.0e6, 7.3e6],
  ['30m', 10.1e6, 10.15e6],
  ['20m', 14.0e6, 14.35e6],
  ['17m', 18.068e6, 18.168e6],
  ['15m', 21.0e6, 21.45e6],
  ['12m', 24.89e6, 24.99e6],
  ['11m', 26.96e6, 27.99625e6],
  ['10m', 28.0e6, 29.7e6],
];
export const GENERAL = 'gen';

export function bandName(hz: number): string {
  return BANDS.find(([, lo, hi]) => hz >= lo && hz <= hi)?.[0] ?? GENERAL;
}

const N2ADR_LPF: [top: number, code: number][] = [
  [2.0e6, 0x01],
  [4.0e6, 0x02],
  [7.3e6, 0x04],
  [14.35e6, 0x08],
  [21.45e6, 0x10],
  [29.7e6, 0x20],
];
export const N2ADR_HPF = 0x40;
/** The high-pass: 3 dB down at 2.5 MHz (15 dB at 1.9 MHz, 18 at 1.8; flat from 3 MHz). Its corner, and from where
 * the automatic and band filters put it in. */
export const HPF_CORNER_HZ = 2.5e6;
export const HPF_BELOW_HZ = 3.0e6;

/** The N2ADR board's low-passes, as the receive filter picker shows them. */
export const LPFS: { name: string; top: number; code: number }[] = [
  { name: '160', top: 2.0e6, code: 0x01 },
  { name: '80', top: 4.0e6, code: 0x02 },
  { name: '60/40', top: 7.3e6, code: 0x04 },
  { name: '30/20', top: 14.35e6, code: 0x08 },
  { name: '17/15', top: 21.45e6, code: 0x10 },
  { name: '12/10', top: 29.7e6, code: 0x20 },
];

/** The pins a filter board drives: its filters' alone (a band's own pins set only the others). */
export function boardPins(board: string): number {
  return board === 'n2adr' ? 0x7f : 0;
}

/** A receive code's filters: whether the high-pass is in, and the low-pass by its bands (null: none); null without a
 * filter board. */
export function filtersIn(board: string, code: number): { hpf: boolean; lpf: string | null } | null {
  if (board !== 'n2adr') return null;
  return { hpf: !!(code & N2ADR_HPF), lpf: LPFS.find((x) => code & x.code)?.name ?? null };
}

/** A transmit code's low-pass by its bands ('': none covers the frequency, transmit refused); null without a filter
 * board. */
export function txLpf(board: string, code: number): string | null {
  if (board !== 'n2adr') return null;
  return LPFS.find((x) => code & x.code)?.name ?? '';
}

/** A receive code's filters in words: "HPF + 30/20 m LPF", "HPF only", "no filter". */
export function rxFilterText(board: string, code: number): string {
  const f = filtersIn(board, code);
  if (!f) return 'no filter board';
  if (f.hpf && f.lpf) return `HPF + ${f.lpf} m LPF`;
  if (f.hpf) return 'HPF only';
  if (f.lpf) return `${f.lpf} m LPF only`;
  return 'no filter (bypass)';
}

/** Receivers the filters cut: below the pass band's low edge or above its high one (Hz; 0: nothing cut there). */
export function cutBy(rx: { id: number; hz: number }[], lo: number, hi: number): { id: number; hz: number; side: 'below' | 'above' }[] {
  const out: { id: number; hz: number; side: 'below' | 'above' }[] = [];
  for (const r of rx) {
    if (!(r.hz > 0)) continue;
    if (lo > 0 && r.hz < lo) out.push({ ...r, side: 'below' });
    else if (hi > 0 && r.hz > hi) out.push({ ...r, side: 'above' });
  }
  return out;
}

/** The board's transmit low-pass for a frequency; null: none covers it (transmit refused). */
export function txFilter(board: string, hz: number): number | null {
  if (board !== 'n2adr') return 0;
  return N2ADR_LPF.find(([top]) => hz <= top)?.[1] ?? null;
}

/** A band's worked-out codes (receive: the band's own filters, as "auto" with receivers on that band alone).
 * gen: nothing (no single band). */
export function workedOut(board: string, rxFilter: string, band: string, manual = 0): { rx: number; tx: number | null } {
  const b = BANDS.find((x) => x[0] === band);
  if (!b) return { rx: rxFilter === 'manual' && board === 'n2adr' ? manual : 0, tx: board === 'n2adr' ? null : 0 };
  const mid = (b[1] + b[2]) / 2;
  const tx = txFilter(board, mid);
  if (board !== 'n2adr' || rxFilter === 'off') return { rx: 0, tx };
  if (rxFilter === 'manual') return { rx: manual, tx };
  return { rx: (tx ?? 0) | (b[1] >= HPF_BELOW_HZ ? N2ADR_HPF : 0), tx };
}

/** The pins as text: "1 4 7", or "none". */
export function pinsText(code: number): string {
  const p = [1, 2, 3, 4, 5, 6, 7].filter((n) => code & (1 << (n - 1)));
  return p.length ? p.join(' ') : 'none';
}

/** A band's own settings: pins (-1: as worked out), the I/O board's antennas (0: the first). */
export type BandSetting = { band: string; rx: number; tx: number; antRx: number; antTx: number };

/** The bands' own settings with one changed; a band left all as worked out dropped. */
export function withBand(list: BandSetting[], band: string, change: Partial<Omit<BandSetting, 'band'>>): BandSetting[] {
  const cur = list.find((b) => b.band === band) ?? { band, rx: -1, tx: -1, antRx: 0, antTx: 0 };
  const next = { ...cur, ...change };
  const rest = list.filter((b) => b.band !== band);
  return next.rx < 0 && next.tx < 0 && !next.antRx && !next.antTx ? rest : [...rest, next];
}
