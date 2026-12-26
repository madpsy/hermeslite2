// What an RTTY QSO worked by itself sends and logs on the page: the memories, the serial, the logbook.
import { beforeEach, describe, expect, it, vi } from 'vitest';
const h = vi.hoisted(() => {
  const kv = new Map<string, string>();
  (globalThis as { localStorage?: unknown }).localStorage = { getItem: (k: string) => kv.get(k) ?? null, setItem: (k: string, v: string) => void kv.set(k, v), removeItem: (k: string) => void kv.delete(k) };
  return { kv, book: null as null | { id: number; exch?: string; call?: string }, count: 0, ok: true, logged: [] as unknown[] };
});
vi.mock('./logbook', () => ({
  useLog: { getState: () => ({ lookup: { idx: { book: Array(h.count).fill(h.book?.id ?? 0) } } }) },
  activeBook: () => (h.book ? { id: h.book.id, station_call: h.book.call ?? '', my_grid: '' } : null),
  settingsOf: () => ({ exch: h.book?.exch }),
  isContest: () => !!h.book?.exch,
  logFromKeyer: async (p: unknown) => (h.logged.push(p), h.ok),
}));
import { pageEnv } from './rttyauto';
import * as M from './cwmem';
import { saveStation } from './station';

const GOT = { rst: '599', exch: '042', name: '', qth: '' };
const text = (e: ReturnType<typeof pageEnv>, k: Parameters<typeof e.text>[0], c = 'K1ABC') => {
  const t = e.text(k, c);
  return 'text' in t ? t.text.trim() : t.why;
};

describe('what it sends and logs', () => {
  beforeEach(() => {
    h.kv.clear();
    Object.assign(h, { book: null, count: 0, ok: true });
    h.logged.length = 0;
    saveStation({ call: 'M0ABC', locator: 'IO91' });
  });

  it('no contest: the serial box, one on after each QSO logged and only then', async () => {
    const e = pageEnv(() => 0, () => true);
    expect(e.needExch()).toBe(false);
    expect(text(e, 'cq', '')).toBe('CQ TEST M0ABC M0ABC CQ');
    expect(text(e, 'exch')).toBe('K1ABC 599 001 001 K1ABC');
    expect(text(e, 'repeat')).toBe('599 001 001 599 001 001');
    h.ok = false;
    expect(await e.log('K1ABC', GOT)).toBe(false);
    expect(M.load(M.RTTY_BOOK).nr).toBe(1);
    h.ok = true;
    // (their call corrected since: the same QSO)
    expect(await e.log('K1ABD', { ...GOT, name: 'BOB', qth: 'OHIO' })).toBe(true);
    expect(h.logged.at(-1)).toEqual({ call: 'K1ABD', mode: 'RTTY', rstSent: '599', rstRcvd: '599', srx: '042', serial: 1, extra: { NAME: 'BOB', QTH: 'OHIO' } });
    expect(M.load(M.RTTY_BOOK).nr).toBe(2);
    expect(text(e, 'exch', 'N1XX')).toBe('N1XX 599 002 002 N1XX');
  });

  it('a contest with no serial: the logbook’s exchange, and no serial logged', async () => {
    h.book = { id: 7, exch: '14' };
    const e = pageEnv(() => 0, () => true);
    expect(text(e, 'exch')).toBe('K1ABC 599 14 14 K1ABC');
    await e.log('K1ABC', GOT);
    expect((h.logged.at(-1) as { serial: number | null }).serial).toBe(null);
    expect(M.load(M.RTTY_BOOK).nr).toBe(1);
  });

  it('a contest’s serial is the logbook’s; the next caller gets the next one though the server hasn’t answered', async () => {
    h.book = { id: 7, exch: '599 #' };
    h.count = 41;
    const e = pageEnv(() => 0, () => true);
    expect(e.needExch()).toBe(true);
    expect(text(e, 'exch')).toBe('K1ABC 599 042 042 K1ABC');
    h.count = 45; // (others logged by another page: this station still gets what it was sent)
    expect(text(e, 'repeat')).toBe('599 042 042 599 042 042');
    await e.log('K1ABC', GOT);
    expect((h.logged.at(-1) as { serial: number }).serial).toBe(42);
    expect(M.load(M.RTTY_BOOK).nr).toBe(1);
    h.count = 41;
    expect(text(e, 'exch', 'N1XX')).toBe('N1XX 599 043 043 N1XX');
    h.book = { id: 8, exch: '599 #' };
    h.count = 0;
    expect(text(e, 'exch', 'W9XYZ')).toBe('W9XYZ 599 001 001 W9XYZ');
  });

  it('what a message needs and hasn’t got: said, not sent without', () => {
    saveStation({ call: '', locator: '' });
    const e = pageEnv(() => 0, () => true);
    expect(e.me()).toBe('');
    expect(text(e, 'cq', '')).toMatch(/needs \{MYCALL\}/);
    h.book = { id: 1, call: 'G1XYZ' };
    expect(e.me()).toBe('G1XYZ');
    expect(text(e, 'cq', '')).toBe('CQ TEST G1XYZ G1XYZ CQ');
  });
});
