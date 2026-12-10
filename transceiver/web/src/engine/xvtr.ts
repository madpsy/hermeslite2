// Transverters: an IF window on the HL2 that stands for an RF band. While one is in use and a frequency is inside
// its IF window, what's shown (and what CAT and spots speak) is the RF: the IF plus the offset.

export interface Xvtr {
  name: string;
  rfHz: number;
  ifHz: number;
  widthHz: number;
  rxOc: number;
  txOc: number;
  maxDrive: number;
  pa: boolean;
}

export const covers = (x: Xvtr, ifHz: number) => ifHz >= x.ifHz && ifHz <= x.ifHz + x.widthHz;
export const offset = (x: Xvtr) => x.rfHz - x.ifHz;
export const coversRf = (x: Xvtr, rfHz: number) => rfHz >= x.rfHz && rfHz <= x.rfHz + x.widthHz;

/** The transverter in use for an IF frequency (the named one, if the frequency is in its window). */
export function inUse(list: Xvtr[], name: string, ifHz: number): Xvtr | null {
  const x = name ? list.find((t) => t.name === name) : undefined;
  return x && covers(x, ifHz) ? x : null;
}

/** What to show for an HL2 frequency. */
export function shown(list: Xvtr[], name: string, ifHz: number): number {
  const x = inUse(list, name, ifHz);
  return x ? ifHz + offset(x) : ifHz;
}

/** An RF frequency (typed, from CAT or a spot) as the HL2 frequency and the transverter it needs ('' none):
 * the one in use first; else, past the HL2's own range, any whose RF window holds it; else as given (a frequency
 * the HL2 tunes itself stays its own, even under a converter's RF: that one is chosen on the band row). */
export function toIf(list: Xvtr[], name: string, rfHz: number): { hz: number; xvtr: string } {
  const cur = list.find((t) => t.name === name);
  const x = cur && coversRf(cur, rfHz) ? cur : rfHz > HL2_MAX ? list.find((t) => coversRf(t, rfHz)) : undefined;
  return x ? { hz: rfHz - offset(x), xvtr: x.name } : { hz: rfHz, xvtr: '' };
}

/** The top of the HL2's own range, Hz. */
export const HL2_MAX = 38.4e6;

/** A new transverter's starting values: 2 m on a 10 m IF, the low-level output, a low drive. */
export function fresh(list: Xvtr[]): Xvtr {
  let n = 1;
  while (list.some((x) => x.name === (n === 1 ? '2m' : `XV${n}`))) n++;
  return { name: n === 1 ? '2m' : `XV${n}`, rfHz: 144e6, ifHz: 28e6, widthHz: 2e6, rxOc: 0, txOc: 0, maxDrive: 4, pa: false };
}

/** What's wrong with one (as the server checks), or ''. */
export function problem(list: Xvtr[], i: number): string {
  const x = list[i]!;
  const n = x.name.trim();
  if (!n || n.length > 16) return 'Name: 1–16 characters';
  if (list.some((y, j) => j < i && y.name.trim() === n)) return 'Another has this name';
  if (!(x.ifHz > 0 && x.widthHz > 0 && x.ifHz + x.widthHz <= 38.4e6)) return 'The IF window must lie within 0–38.4 MHz';
  if (!(x.rfHz > 0)) return 'RF must be above 0';
  if (!(x.maxDrive >= 0 && x.maxDrive <= 15)) return 'Drive: 0–15';
  return '';
}
