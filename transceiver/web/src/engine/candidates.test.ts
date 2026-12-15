import { describe, expect, it } from 'vitest';
import * as C from './candidates';
import type { Spot } from './hearing';

const MIN = 60_000;
const NOW = 1_800_000_000_000;
const spot = (rx: string, ago: number, snr: number | null = -12, band = '40m', mode = 'FT8'): Spot => ({ rx, rxGrid: 'JO01', hz: 7_074_000, band, mode, snr, tMs: NOW - ago, gotMs: NOW - ago });

describe('evidence', () => {
  const spots = [spot('DL1ABC', 25 * MIN, -20), spot('DL1ABC', 3 * MIN, -9), spot('G4XYZ', 2 * MIN, null, '20m'), spot('F5AAA/P', 4 * MIN, -15)];
  const overs = [1, 4, 6, 8, 10, 12].map((m) => NOW - m * MIN);

  it('a spot of me on this band and mode lately: hears, its newest', () => {
    expect(C.evidenceOf('DL1ABC', '40m', 'FT8', NOW, spots, undefined, [])).toEqual({ kind: 'hears', snr: -9, ageMs: 3 * MIN });
    // (by base call: the spot's /P or the decode's)
    expect(C.evidenceOf('F5AAA', '40m', 'FT8', NOW, spots, undefined, []).kind).toBe('hears');
    expect(C.evidenceOf('PA/DL1ABC', '40m', 'FT8', NOW, spots, undefined, []).kind).toBe('hears');
  });

  it('another band or mode, or too old: not evidence of hearing', () => {
    expect(C.evidenceOf('G4XYZ', '40m', 'FT8', NOW, spots, undefined, []).kind).toBe('unknown');
    expect(C.evidenceOf('DL1ABC', '40m', 'FT4', NOW, spots, undefined, []).kind).toBe('unknown');
    expect(C.evidenceOf('DL1ABC', '40m', 'FT8', NOW + 30 * MIN, spots, undefined, []).kind).toBe('unknown');
  });

  it('a reporter silent through enough overs old enough to have been spotted: not', () => {
    // (overs 6..12 min ago count: 4 of them; 1 and 4 min ago are too young)
    expect(C.evidenceOf('K1ABC', '40m', 'FT8', NOW, spots, true, overs)).toEqual({ kind: 'not', overs: 4 });
    expect(C.evidenceOf('K1ABC', '40m', 'FT8', NOW, spots, true, overs.slice(0, 4))).toEqual({ kind: 'unknown' });
    // (not a reporter, or not known: no evidence)
    expect(C.evidenceOf('K1ABC', '40m', 'FT8', NOW, spots, false, overs).kind).toBe('unknown');
    expect(C.evidenceOf('K1ABC', '40m', 'FT8', NOW, spots, undefined, overs).kind).toBe('unknown');
  });
});

describe('the hunt', () => {
  const hears = (snr: number | null): C.Evidence => ({ kind: 'hears', snr, ageMs: MIN });
  it('by signal: as ever', () => {
    expect(C.huntScore(-10, { kind: 'unknown' }, 1, 'signal')).toBe(-14);
    expect(C.huntScore(-10, { kind: 'not', overs: 4 }, 0, 'signal')).toBe(-10);
  });
  it('hears me first: every one hearing me before any not known (by the weaker way); not never', () => {
    expect(C.huntScore(-5, hears(-15), 0, 'hears')).toBe(C.HEARS_FIRST - 15);
    expect(C.huntScore(-15, hears(-5), 0, 'hears')).toBe(C.HEARS_FIRST - 15);
    expect(C.huntScore(-15, hears(null), 0, 'hears')).toBe(C.HEARS_FIRST - 15);
    expect(C.huntScore(-5, { kind: 'unknown' }, 0, 'hears')).toBe(-5);
    // (a weak one hearing me, piled up, still before a strong one not known)
    expect(C.huntScore(-18, hears(-24), 3, 'hears')!).toBeGreaterThan(C.huntScore(20, { kind: 'unknown' }, 0, 'hears')!);
    expect(C.huntScore(-5, { kind: 'not', overs: 3 }, 0, 'hears')).toBeNull();
  });
  it('only hearing me', () => {
    expect(C.huntScore(-5, { kind: 'unknown' }, 0, 'only')).toBeNull();
    expect(C.huntScore(-5, hears(-10), 2, 'only')).toBe(C.HEARS_FIRST - 18);
  });
  it('places and wants', () => {
    expect(C.placesOf('Japan|Brazil', '')).toEqual({ countries: ['Japan', 'Brazil'], continents: [] });
    expect(C.placesOf('', '')).toEqual({ countries: [], continents: [] });
    expect(C.needPasses(null, 'any')).toBe(true);
    expect(C.needPasses('grid', 'new')).toBe(true);
    expect(C.needPasses('grid', 'dxcc')).toBe(false);
    expect(C.needPasses('dxcc', 'dxcc')).toBe(true);
    expect(C.needPasses(null, 'new')).toBe(false);
  });
});

describe('odd and even', () => {
  const base = { flip: 'smart' as C.Flip, after: 6, stay: 4, overs: 0, unanswered: 0, listening: 0, mine: 0 };
  it('never', () => expect(C.flipWhy({ ...base, flip: 'off', overs: 99, unanswered: 99, mine: 99 })).toBeNull());
  it('every so many overs', () => {
    expect(C.flipWhy({ ...base, flip: 'every', overs: 5 })).toBeNull();
    expect(C.flipWhy({ ...base, flip: 'every', overs: 6 })).toBe('every');
  });
  it('smart: CQs unanswered, to look', () => {
    expect(C.flipWhy({ ...base, unanswered: 5, overs: 5 })).toBeNull();
    expect(C.flipWhy({ ...base, unanswered: 6, overs: 6 })).toBe('quiet');
  });
  it('smart: more worth calling in my own cycle, after a stay', () => {
    expect(C.flipWhy({ ...base, overs: 4, mine: 7, listening: 4 })).toBe('better');
    expect(C.flipWhy({ ...base, overs: 3, mine: 7, listening: 4 })).toBeNull();
    expect(C.flipWhy({ ...base, overs: 4, mine: 6, listening: 4 })).toBeNull();
    expect(C.flipWhy({ ...base, overs: 4, mine: 1.5, listening: 0 })).toBeNull();
  });
  it('a cycle scored by its stations lately', () => {
    const seen = new Map<string, C.Seen>([
      ['DL1ABC', { parity: 0, ms: NOW - MIN, cq: true }],
      ['G4XYZ', { parity: 0, ms: NOW - 2 * MIN, cq: false }],
      ['K1ABC', { parity: 1, ms: NOW - MIN, cq: true }],
      ['OLD', { parity: 0, ms: NOW - 30 * MIN, cq: true }],
    ]);
    const worth = (c: string) => (c === 'DL1ABC' ? 3 : c === 'G4XYZ' ? 1 : 1);
    expect(C.sideScore(seen, 0, NOW, worth)).toBe(3 * 1.5 + 1);
    expect(C.sideScore(seen, 1, NOW, worth)).toBe(1.5);
    expect(C.worthOf({ kind: 'not', overs: 3 })).toBe(0);
  });
});

describe('candidates', () => {
  const me = ['M9PSY'];
  const d = (message: string, snr: number, ago = MIN) => ({ periodMs: NOW - ago, message, snr });
  it('what a station is doing', () => {
    expect(C.doingOf('CQ DL1ABC JO62', me)).toEqual({ call: 'DL1ABC', doing: 'cq' });
    expect(C.doingOf('CQ DX K1ABC FN42', me)).toEqual({ call: 'K1ABC', doing: 'cq' });
    expect(C.doingOf('M9PSY F5AAA JN18', me)).toEqual({ call: 'F5AAA', doing: 'me' });
    expect(C.doingOf('G4XYZ EA1ZZ RR73', me)).toEqual({ call: 'EA1ZZ', doing: 'free' });
    expect(C.doingOf('G4XYZ EA1ZZ R-10', me)).toEqual({ call: 'EA1ZZ', doing: 'busy' });
    expect(C.doingOf('G4XYZ M9PSY -10', me)).toBeNull();
    expect(C.doingOf('TNX BOB 73 GL', me)).toBeNull();
  });
  it('latest message each, ranked: free and hearing me first', () => {
    const decs = [d('CQ DL1ABC JO62', -10, 1.5 * MIN), d('G4XYZ DL1ABC -05', -10), d('CQ K1ABC FN42', -20), d('CQ OH1AA KP20', -2), d('M9PSY F5AAA JN18', -18), d('G4XYZ EA1ZZ RR73', -8), d('CQ OLD1 JO01', 0, 5 * MIN)];
    const ev = (c: string): C.Evidence => (c === 'K1ABC' || c === 'EA1ZZ' ? { kind: 'hears', snr: -12, ageMs: MIN } : c === 'OH1AA' ? { kind: 'not', overs: 4 } : { kind: 'unknown' });
    const list = C.candidatesOf(decs, NOW - C.LIST_MS, me, ev, () => false);
    expect(list.map((c) => `${c.doing} ${c.call}`)).toEqual(['me F5AAA', 'cq K1ABC', 'cq OH1AA', 'free EA1ZZ', 'busy DL1ABC']);
    expect(list.filter(C.ready).map((c) => c.call)).toEqual(['K1ABC', 'EA1ZZ']);
    expect(C.candidatesOf(decs, NOW - C.LIST_MS, me, ev, (c) => c === 'K1ABC').map((c) => c.call)).not.toContain('K1ABC');
  });
});

describe('priority', () => {
  it('parsed, unknown and repeated names dropped', () => {
    expect(C.priorityOf('cont,dxcc,grid')).toEqual(['cont', 'dxcc', 'grid']);
    expect(C.priorityOf('grid, x ,grid,cont')).toEqual(['grid', 'cont']);
    expect(C.priorityOf('')).toEqual([]);
  });
  it("a station's tier: the first of its news in the list", () => {
    const p = C.priorityOf('cont,dxcc,grid');
    expect(C.tierOf(new Set(['cont', 'dxcc', 'grid']), p)).toBe(0);
    expect(C.tierOf(new Set(['dxcc', 'grid']), p)).toBe(1);
    expect(C.tierOf(new Set(['grid']), p)).toBe(2);
    expect(C.tierOf(new Set(), p)).toBe(3);
    expect(C.tierOf(new Set(['dxcc']), C.priorityOf('grid'))).toBe(1);
  });
  it('the list ranked by tier after what each is doing', () => {
    const d = (message: string, snr: number) => ({ periodMs: NOW - MIN, message, snr });
    const list = C.candidatesOf([d('CQ DL1ABC JO62', 0), d('CQ JA1ABC PM95', -20), d('CQ ZS1AA KF05', -15)], NOW - C.LIST_MS, ['M9PSY'], () => ({ kind: 'unknown' }), () => false, (c) => (c === 'ZS1AA' ? 0 : c === 'JA1ABC' ? 1 : 3));
    // (hearing me first, as the hunt's 'hears me first': DL1ABC, hearing me, before the priority's)
    const hears = (c: string) => (c === 'DL1ABC' ? { kind: 'hears' as const, snr: -10 } : { kind: 'unknown' as const });
    expect(C.candidatesOf([d('CQ DL1ABC JO62', 0), d('CQ JA1ABC PM95', -20), d('CQ ZS1AA KF05', -15)], NOW - C.LIST_MS, ['M9PSY'], hears as never, () => false, (c) => (c === 'ZS1AA' ? 0 : c === 'JA1ABC' ? 1 : 3), true).map((c) => c.call)).toEqual(['DL1ABC', 'ZS1AA', 'JA1ABC']);
    expect(list.map((c) => c.call)).toEqual(['ZS1AA', 'JA1ABC', 'DL1ABC']);
  });
  it('wants: a new continent is a new country', () => {
    expect(C.needPasses('cont', 'dxcc')).toBe(true);
    expect(C.needPasses('grid', 'dxcc')).toBe(false);
  });
});

describe('the ignore list', () => {
  const H = 3_600_000;
  it('attempts counted within the window, however far apart; then ignored; taken off one, several, all', () => {
    C.unignore('all');
    expect(C.attemptFailed('K1ABC', '40m', 3, 12 * H, NOW)).toBe(false);
    expect(C.attemptFailed('K1ABC', '40m', 3, 12 * H, NOW + 5 * H)).toBe(false);
    // (the first now outside a 6 h window: 2 in it)
    expect(C.attemptFailed('K1ABC/P', '20m', 3, 6 * H, NOW + 9 * H)).toBe(false);
    expect(C.attemptFailed('K1ABC', '20m', 3, 12 * H, NOW + 10 * H)).toBe(true);
    expect(C.isIgnored('K1ABC/QRP')).toBe(true);
    expect(C.useIgnore.getState().ignored.K1ABC).toEqual({ at: NOW + 10 * H, band: '20m', n: 4 });
    C.attemptFailed('G4XYZ', '40m', 2, H, NOW);
    C.attemptFailed('G4XYZ', '40m', 2, H, NOW + 1);
    C.attemptFailed('F5AAA', '40m', 1, H, NOW);
    expect(Object.keys(C.useIgnore.getState().ignored).sort()).toEqual(['F5AAA', 'G4XYZ', 'K1ABC']);
    C.unignore(['G4XYZ', 'F5AAA']);
    expect(Object.keys(C.useIgnore.getState().ignored)).toEqual(['K1ABC']);
    C.unignore('all');
    expect(C.isIgnored('K1ABC')).toBe(false);
  });
  it('never with 0; a QSO takes one off; entries expire', () => {
    C.unignore('all');
    for (let i = 0; i < 9; i++) expect(C.attemptFailed('K1ABC', '40m', 0, H, NOW + i)).toBe(false);
    C.attemptFailed('G4XYZ', '40m', 1, H, NOW);
    C.worked('G4XYZ');
    expect(C.isIgnored('G4XYZ')).toBe(false);
    C.attemptFailed('F5AAA', '40m', 1, H, NOW);
    C.expireIgnored(0, NOW + 1000 * H);
    expect(C.isIgnored('F5AAA')).toBe(true);
    C.expireIgnored(24 * H, NOW + 23 * H);
    expect(C.isIgnored('F5AAA')).toBe(true);
    C.expireIgnored(24 * H, NOW + 24 * H);
    expect(C.isIgnored('F5AAA')).toBe(false);
  });
});

describe('kept with the session', () => {
  it('the ignore list and my overs read back after a reload', () => {
    const mem = new Map<string, string>();
    const g = globalThis as { localStorage?: unknown };
    const was = g.localStorage;
    g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) };
    try {
      C.reload();
      C.unignore('all');
      C.attemptFailed('K1ABC', '40m', 2, 3_600_000, NOW);
      C.attemptFailed('K1ABC', '40m', 2, 3_600_000, NOW + 1);
      C.attemptFailed('G4XYZ', '40m', 3, 3_600_000, NOW);
      C.sentOver('40m', 'FT8', NOW - 7 * MIN);
      C.sentOver('20m', 'FT4', NOW - 8 * MIN);
      const st = C.useIgnore.getState();
      C.useIgnore.setState({ tries: {}, ignored: {} });
      C.reload();
      expect(C.useIgnore.getState()).toEqual(st);
      expect(C.isIgnored('K1ABC')).toBe(true);
      expect(C.oversOn('40m', 'FT8')).toEqual([NOW - 7 * MIN]);
      expect(C.oversOn('20m', 'FT4')).toEqual([NOW - 8 * MIN]);
    } finally {
      g.localStorage = was;
    }
  });
});
