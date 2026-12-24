// The contest's readout, score, verdict, call history and calendar as drawn; and the Needed panel, never-answer menu.

import { afterEach, beforeAll, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
  g.document = { baseURI: 'https://hl2trx.local:8443/', addEventListener: () => {} };
});

import { renderToStaticMarkup } from 'react-dom/server';
import ctyText from '../../public/cty/cty.dat?raw';
import * as CN from '../engine/contestnow';
import * as cty from '../engine/cty';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as N from '../engine/needed';
import { ScoreChip, ScoreDialog, spanText, VerdictText } from './Contest';
import { NeededPanel } from './Needed';
import * as needctl from './needctl';
import * as never from '../engine/never';
import { stationMenu } from './FtCells';
import { useStore } from '../store';
import * as spotsctl from './spotsctl';

const text = (el: React.ReactElement) => renderToStaticMarkup(el).replace(/<[^>]+>/g, ' ').replace(/&#x27;/g, '’').replace(/&amp;/g, '&').replace(/\s+/g, ' ').trim();
const book = (o: Partial<LB.Book> = {}) => ({ id: 1, name: 'WW 2026', station_call: 'M0XYZ', operator: '', my_grid: 'IO91', contest: 'CQ-WW-CW', settings: { exch: '14' }, count: 2, last_ms: 0, ...o }) as LB.Book;
type Q = [string, string, string];
/** The logbook as a rendered component sees it. */
const put = (b: LB.Book, qs: Q[]) => {
  const n = qs.length;
  const idx: LF.Index = { version: n, id: qs.map((_, i) => i + 1), book: qs.map(() => 1), call: qs.map((q) => q[0]), at: qs.map((_, i) => Date.now() - (n - i) * 60_000), band: qs.map((q) => q[1]), mode: qs.map(() => 'CW'), grid: qs.map(() => ''), conf: qs.map(() => 0), state: qs.map(() => ''), cqz: qs.map(() => 0), exch: qs.map((q) => q[2]) };
  const o = { books: [b], call: 'M0XYZ', version: Date.now() + Math.random(), lookup: LF.lookupOf(idx) };
  LB.useLog.setState(o);
  Object.assign(LB.useLog.getInitialState(), o);
};
const dialog = (b: LB.Book) => text(<ScoreDialog c={{ book: b, score: CN.scoreOf(b) }} onClose={() => {}} />);

beforeAll(async () => {
  vi.stubGlobal('fetch', async () => new Response(ctyText));
  await new Promise<void>((r) => void cty.onReady(r));
  vi.unstubAllGlobals();
});
afterEach(() => {
  vi.restoreAllMocks();
  never.remove(never.useNever.getState().list.map((x) => x.p));
});

it('the readout: only in a contest’s logbook; the score, or the QSOs where it’s not known', () => {
  put(book({ contest: '' }), [['DL1ABC', '20m', '14']]);
  expect(text(<ScoreChip at="top" />)).toBe('');
  put(book(), [['DL1ABC', '20m', '14'], ['K1ABC', '20m', '05']]);
  expect(text(<ScoreChip at="top" />)).toBe('16 pts · 2/h');
  expect(text(<ScoreChip at="top" short />)).toBe('16');
  expect(text(<ScoreChip at="log" />)).toBe('Score 16');
  put(book(), [['DL1ABC', '20m', '']]);
  expect(text(<ScoreChip at="top" short />)).toBe('1 !');
  put(book({ contest: 'JIDX-CW' }), [['JA1ABC', '20m', '101']]);
  expect(text(<ScoreChip at="top" short />)).toBe('1 Q');
  expect(text(<ScoreChip at="log" />)).toBe('Score not known');
});

it('the score’s detail: bands and multipliers, what’s missing and what isn’t counted, by whose rules', () => {
  const b = book();
  put(b, [['DL1ABC', '20m', '14'], ['K1ABC', '40m', '05'], ['K2ABC', '40m', '']]);
  const t = dialog(b);
  expect(t).toContain('CQ World Wide DX, CW');
  expect(t).toMatch(/28 7 QSO points × 4 multipliers/);
  expect(t).toMatch(/Band QSOs Points Zones Countries 40m 2 6 1 1 20m 1 1 1 1 All 3 7 2 2/);
  expect(t).toMatch(/To put right \(1\).*K2ABC 40m/);
  expect(t).toContain('the sponsor’s rules');
  put(b, []);
  expect(dialog(b)).toContain('No QSOs yet');
});

it('no number for a contest whose rules aren’t here', () => {
  const b = book({ contest: 'JIDX-CW' });
  put(b, [['JA1ABC', '20m', '101'], ['JA2ABC', '40m', '101']]);
  const t = dialog(b);
  expect(t).toContain('Score not known');
  expect(t).toContain('JIDX-CW’s rules aren’t in this program');
  expect(t).not.toMatch(/point|multiplier|sponsor/);
  expect(t).toMatch(/40m 1 20m 1|20m 1 40m 1/);
});

it('what a call would be, in words: certain and expected told apart', () => {
  const v = (o: object) => text(<VerdictText v={o as never} />);
  expect(v({ kind: 'mult', points: 3, mults: [{ kind: 'zone', key: '25', text: 'zone 25', guess: true }, { kind: 'cty', key: 'Japan', text: 'Japan' }], missing: '' })).toBe('NEW MULT: Japan , and zone 25 if as expected · 3 points');
  expect(v({ kind: 'mult', points: 1, mults: [{ kind: 'zone', key: '3', text: 'zone 3', guess: true }], missing: '' })).toBe('New mult zone 3 if as expected · 1 point');
  expect(v({ kind: 'qso', points: 3, mults: [], missing: 'its zone' })).toBe('3 points, no new multiplier that’s certain (its zone would say)');
  expect(v({ kind: 'qso', points: 1, mults: [], missing: '' })).toBe('1 point, no new multiplier');
  expect(v({ kind: 'none', why: 'CW only' })).toBe('No credit: CW only');
  expect(v({ kind: 'dupe' })).toBe('');
});

it('a span’s end says its day only when it’s another', () => {
  const at = (d: number, h: number) => Date.UTC(2026, 11, d, h);
  expect(spanText([at(26, 15), at(27, 15)], false)).toBe('Sat 26 Dec 15:00 – Sun 27 Dec 15:00');
  expect(spanText([at(24, 3), at(24, 4)], false)).toBe('Thu 24 Dec 03:00 – 04:00');
});

it('the Needed panel: who fills a gap and why; what to do where there’s nothing', () => {
  put(book({ contest: '' }), [['DL1ABC', '20m', '']]);
  needctl.heard({ call: 'JA1ABC', hz: 14_025_000, tuneHz: 14_025_000, mode: 'CW', snr: 12, at: Date.now(), cq: true, grid: '', source: 'cw' }, false);
  needctl.heard({ call: 'DL2ABC', hz: 14_026_000, tuneHz: 14_026_000, mode: 'CW', snr: 12, at: Date.now(), cq: true, grid: '', source: 'cw' }, false);
  // (a spot is read where it's kept; one in doubt isn't told of)
  needctl.heard({ call: 'ZL1ABC', hz: 14_027_000, tuneHz: 14_027_000, mode: 'CW', snr: 1, at: Date.now(), cq: true, grid: '', source: 'cw', lowConfidence: true }, false);
  let t = text(<NeededPanel />);
  expect(t).toMatch(/JA1ABC 14\.025 CW/);
  expect(t).toMatch(/Japan/);
  expect(t).not.toMatch(/DL2ABC|ZL1ABC/);
  expect(t).not.toContain('DX cluster');
  const was = useStore.getState().spotCfg;
  Object.assign(useStore.getInitialState(), { spotCfg: { ...was, cluster: false, rbn: false, pota: false, psk: false } });
  expect(text(<NeededPanel />)).toContain('No spots are on, so only what you decode counts. Turn on the DX cluster');
  Object.assign(useStore.getInitialState(), { spotCfg: was });
  never.add('JA1');
  expect(text(<NeededPanel />)).toMatch(/Nobody you need among/);
  never.remove(['JA1']);
  LB.useLog.setState({ books: [] });
  Object.assign(LB.useLog.getInitialState(), { books: [] });
  t = text(<NeededPanel />);
  expect(t).toContain('No logbook yet');
});

it('a click tunes to it: an FT station’s dial, anybody else’s own frequency', () => {
  expect(needctl.tuneHzOf({ hz: 14_075_500, mode: 'FT8' })).toBe(14_074_000);
  expect(needctl.tuneHzOf({ hz: 14_090_000, mode: 'FT8' })).toBe(14_090_000);
  expect(needctl.tuneHzOf({ hz: 475_300, mode: 'FST4' })).toBe(474_200);
  expect(needctl.tuneHzOf({ hz: 14_075_500, mode: 'CW' })).toBe(14_075_500);
  expect(needctl.tuneHzOf({ hz: 14_079_500, mode: 'JS8' })).toBe(14_078_000);
  const go = vi.spyOn(spotsctl, 'tuneTo').mockImplementation(() => undefined as never);
  needctl.tuneTo({ call: 'JA1ABC', hz: 14_075_500, tuneHz: 14_075_500, mode: 'FT8' } as N.Station, 5);
  expect(go.mock.calls[0]![0]).toMatchObject({ call: 'JA1ABC', hz: 14_074_000, mode: 'FT8' });
});

it('a mark for a spot: what the panel is looking for, else none', () => {
  put(book({ contest: '' }), [['DL1ABC', '20m', '']]);
  expect(needctl.markOf({ call: 'JA1ABC', hz: 14_025_000, mode: 'CW' })?.badge).toBe('NEW');
  expect(needctl.markOf({ call: 'DL2ABC', hz: 14_025_000, mode: 'CW' })).toBeNull();
});

it('never answering, from a call’s own menu, and back from the same place', () => {
  const items = () => stationMenu('K1ABC').map((i) => i.text);
  const has = items().findIndex((t) => /never/i.test(t));
  expect(has).toBeGreaterThanOrEqual(0);
  stationMenu('K1ABC')[has]!.run();
  expect(never.isNever('K1ABC')).toBe(true);
  const back = stationMenu('K1ABC').find((i) => /again|allow|stop/i.test(i.text))!;
  back.run();
  expect(never.isNever('K1ABC')).toBe(false);
});
