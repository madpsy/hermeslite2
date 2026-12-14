// The band plan: the bands (for the band buttons) and their segments by use (marked on the scale). The defaults
// follow the IARU HF band plans, simplified to four kinds; the user edits them to their licence and habits, and
// the plan is kept in this browser. Where the radio may transmit is the server's (its TX config), not this.

export type SegKind = 'cw' | 'digi' | 'beacon' | 'phone';
export const SEG_KINDS: SegKind[] = ['cw', 'digi', 'beacon', 'phone'];
export const SEG_NAMES: Record<SegKind, string> = { cw: 'CW', digi: 'Digital', beacon: 'Beacons', phone: 'Phone' };

export interface Segment {
  kind: SegKind;
  lo: number; // Hz
  hi: number;
}
export interface Band {
  name: string;
  lo: number; // Hz
  hi: number;
  segments: Segment[];
}
export interface BandPlan {
  region: number;
  bands: Band[];
}

const KEY = 'hl2trx.bandplan';
const MAX_BANDS = 64;
const MAX_SEGMENTS = 32;

// kHz: [name, lo, hi, segments as kind, lo, hi]
type Row = [string, number, number, [SegKind, number, number][]];

const R1: Row[] = [
  ['160', 1810, 2000, [['cw', 1810, 1838], ['digi', 1838, 1843], ['phone', 1843, 2000]]],
  ['80', 3500, 3800, [['cw', 3500, 3570], ['digi', 3570, 3620], ['phone', 3620, 3800]]],
  ['60', 5351.5, 5366.5, [['cw', 5351.5, 5354], ['phone', 5354, 5366.5]]],
  ['40', 7000, 7200, [['cw', 7000, 7040], ['digi', 7040, 7060], ['phone', 7060, 7200]]],
  ['30', 10100, 10150, [['cw', 10100, 10130], ['digi', 10130, 10150]]],
  ['20', 14000, 14350, [['cw', 14000, 14070], ['digi', 14070, 14099], ['beacon', 14099, 14101], ['digi', 14101, 14112], ['phone', 14112, 14350]]],
  ['17', 18068, 18168, [['cw', 18068, 18095], ['digi', 18095, 18109], ['beacon', 18109, 18111], ['phone', 18111, 18168]]],
  ['15', 21000, 21450, [['cw', 21000, 21070], ['digi', 21070, 21149], ['beacon', 21149, 21151], ['phone', 21151, 21450]]],
  ['12', 24890, 24990, [['cw', 24890, 24915], ['digi', 24915, 24929], ['beacon', 24929, 24931], ['phone', 24931, 24990]]],
  ['10', 28000, 29700, [['cw', 28000, 28070], ['digi', 28070, 28190], ['beacon', 28190, 28225], ['phone', 28225, 29700]]],
];

const R2: Row[] = [
  ['160', 1800, 2000, [['cw', 1800, 1840], ['digi', 1840, 1843], ['phone', 1843, 2000]]],
  ['80', 3500, 4000, [['cw', 3500, 3570], ['digi', 3570, 3600], ['phone', 3600, 4000]]],
  ['60', 5330.5, 5406.5, [['phone', 5330.5, 5406.5]]],
  ['40', 7000, 7300, [['cw', 7000, 7040], ['digi', 7040, 7125], ['phone', 7125, 7300]]],
  ['30', 10100, 10150, [['cw', 10100, 10130], ['digi', 10130, 10150]]],
  ['20', 14000, 14350, [['cw', 14000, 14070], ['digi', 14070, 14099], ['beacon', 14099, 14101], ['digi', 14101, 14150], ['phone', 14150, 14350]]],
  ['17', 18068, 18168, [['cw', 18068, 18095], ['digi', 18095, 18109], ['beacon', 18109, 18111], ['phone', 18111, 18168]]],
  ['15', 21000, 21450, [['cw', 21000, 21070], ['digi', 21070, 21149], ['beacon', 21149, 21151], ['phone', 21151, 21450]]],
  ['12', 24890, 24990, [['cw', 24890, 24915], ['digi', 24915, 24929], ['beacon', 24929, 24931], ['phone', 24931, 24990]]],
  ['10', 28000, 29700, [['cw', 28000, 28070], ['digi', 28070, 28190], ['beacon', 28190, 28300], ['phone', 28300, 29700]]],
];

const R3: Row[] = R2.map(([n, lo, hi, s]): Row => {
  if (n === '80') return ['80', 3500, 3900, [['cw', 3500, 3535], ['digi', 3535, 3600], ['phone', 3600, 3900]]];
  if (n === '60') return ['60', 5351.5, 5366.5, [['cw', 5351.5, 5354], ['phone', 5354, 5366.5]]];
  return [n, lo, hi, s];
});

const ROWS: Record<number, Row[]> = { 1: R1, 2: R2, 3: R3 };

/** The region's default plan. */
export function defaultPlan(region: number): BandPlan {
  const rows = ROWS[region] ?? R1;
  return {
    region: ROWS[region] ? region : 1,
    bands: rows.map(([name, lo, hi, segs]) => ({
      name,
      lo: lo * 1e3,
      hi: hi * 1e3,
      segments: segs.map(([kind, a, b]) => ({ kind, lo: a * 1e3, hi: b * 1e3 })),
    })),
  };
}

/** A plan from untrusted JSON (an import, or what was saved): checked and sorted, or an error saying what's wrong. */
export function parsePlan(v: unknown): BandPlan | string {
  if (typeof v !== 'object' || v === null) return 'not a band plan';
  const o = v as { region?: unknown; bands?: unknown };
  const region = typeof o.region === 'number' && [1, 2, 3].includes(o.region) ? o.region : 1;
  if (!Array.isArray(o.bands)) return 'no bands';
  if (o.bands.length > MAX_BANDS) return `at most ${MAX_BANDS} bands`;
  const bands: Band[] = [];
  for (const b of o.bands as unknown[]) {
    const x = b as Partial<Band>;
    const name = typeof x.name === 'string' ? x.name.trim().slice(0, 12) : '';
    if (!name) return 'a band has no name';
    if (!ok(x.lo) || !ok(x.hi) || x.lo >= x.hi) return `band ${name}: its edges must be 0–38.4 MHz, low below high`;
    const segs = Array.isArray(x.segments) ? x.segments : [];
    if (segs.length > MAX_SEGMENTS) return `band ${name}: at most ${MAX_SEGMENTS} segments`;
    const segments: Segment[] = [];
    for (const s of segs as Partial<Segment>[]) {
      if (!s || !SEG_KINDS.includes(s.kind as SegKind)) return `band ${name}: a segment's kind is one of ${SEG_KINDS.join(', ')}`;
      if (!ok(s.lo) || !ok(s.hi) || s.lo >= s.hi) return `band ${name}: a segment's low must be below its high`;
      if (s.lo < x.lo || s.hi > x.hi) return `band ${name}: segment ${khz(s.lo)}–${khz(s.hi)} is outside the band`;
      segments.push({ kind: s.kind as SegKind, lo: s.lo, hi: s.hi });
    }
    segments.sort((a, b) => a.lo - b.lo);
    bands.push({ name, lo: x.lo, hi: x.hi, segments });
  }
  bands.sort((a, b) => a.lo - b.lo);
  for (let i = 1; i < bands.length; i++) {
    if (bands[i]!.lo < bands[i - 1]!.hi) return `bands ${bands[i - 1]!.name} and ${bands[i]!.name} overlap`;
  }
  return { region, bands };
}

function ok(v: unknown): v is number {
  return typeof v === 'number' && Number.isFinite(v) && v >= 0 && v <= 38.4e6;
}

const khz = (hz: number) => `${+(hz / 1e3).toFixed(3)}`;

/** A band's segments as text: "cw 14000-14070, digi 14070-14099" (kHz). */
export function segmentsText(b: Band): string {
  return b.segments.map((s) => `${s.kind} ${khz(s.lo)}-${khz(s.hi)}`).join(', ');
}

/** That text back (kHz), or an error. */
export function parseSegments(text: string): Segment[] | string {
  const out: Segment[] = [];
  for (const part of text.split(/[,;\n]/).map((p) => p.trim()).filter(Boolean)) {
    const m = /^([a-z]+)\s+([\d.]+)\s*[-–]\s*([\d.]+)$/i.exec(part);
    if (!m) return `"${part}": write it as kind low-high in kHz, e.g. cw 14000-14070`;
    const kind = m[1]!.toLowerCase() as SegKind;
    if (!SEG_KINDS.includes(kind)) return `"${part}": the kind is one of ${SEG_KINDS.join(', ')}`;
    out.push({ kind, lo: Number(m[2]) * 1e3, hi: Number(m[3]) * 1e3 });
  }
  return out;
}

export function load(region = 1): BandPlan {
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) {
      const p = parsePlan(JSON.parse(raw));
      if (typeof p !== 'string') return p;
    }
  } catch {
    /* fall through to the default */
  }
  return defaultPlan(region);
}

export function save(p: BandPlan): void {
  localStorage.setItem(KEY, JSON.stringify(p));
}

/** Whether this browser has its own plan (otherwise it follows the radio's region). */
export function custom(): boolean {
  return localStorage.getItem(KEY) !== null;
}

export function reset(): void {
  localStorage.removeItem(KEY);
}

/** The band and segment at a frequency. */
export function at(p: BandPlan, hz: number): { band?: Band; segment?: Segment } {
  const band = p.bands.find((b) => hz >= b.lo && hz < b.hi);
  return { band, segment: band?.segments.find((s) => hz >= s.lo && hz < s.hi) };
}
