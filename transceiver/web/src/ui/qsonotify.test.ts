import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as LB from '../engine/logbook';
import * as N from '../engine/notify';
import { CAT, noteOf, registerCategory, start } from './qsonotify';
import { post } from './notifyctl';

// (notifyctl wants a browser to load in: its post is what's checked)
vi.mock('./notifyctl', () => ({ post: vi.fn() }));

const BOOK: LB.Book = {
  id: 7,
  name: 'Main',
  station_call: '',
  operator: '',
  my_grid: '',
  contest: '',
  settings: {},
  created_ms: 0,
  count: 0,
  last_ms: 0,
};

describe('QSO logged', () => {
  let got: { q: LB.QsoRow; b: LB.Book | null }[] = [];
  let posted: { method: string; path: string }[] = [];

  beforeEach(() => {
    got = [];
    posted = [];
    LB.onLogged((q, b) => got.push({ q, b }));
    const mem = new Map<string, string>();
    vi.stubGlobal('localStorage', {
      getItem: (k: string) => mem.get(k) ?? null,
      setItem: (k: string, v: string) => void mem.set(k, String(v)),
      removeItem: (k: string) => void mem.delete(k),
    });
    LB.useLog.setState({ books: [BOOK], call: '' });
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string, init?: RequestInit) => {
        const method = init?.method ?? 'GET';
        posted.push({ method, path });
        if (path.startsWith('/api/log/qsos')) {
          const body = JSON.parse(String(init?.body)) as {
            fields: Record<string, string>;
          };
          return new Response(
            JSON.stringify({
              qso: { id: 1, book: BOOK.id, fields: body.fields },
            }),
            { status: 200 },
          );
        }
        return new Response('{}', { status: 404 });
      }),
    );
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    LB.onLogged(null);
  });

  const fields = {
    CALL: 'G4ABC',
    BAND: '20m',
    MODE: 'FT8',
    QSO_DATE: '20261221',
    TIME_ON: '120000',
  };

  it('a decoder’s QSO logged: told once, with the QSO as kept and its logbook', async () => {
    expect(await LB.logQso(fields)).toBe(true);
    expect(got).toHaveLength(1);
    expect(got[0]!.q.fields.CALL).toBe('G4ABC');
    expect(got[0]!.b?.name).toBe('Main');
  });

  it('started: a logged QSO posted as the notification', async () => {
    const stop = start();
    vi.mocked(post).mockClear();
    expect(await LB.logQso(fields)).toBe(true);
    expect(vi.mocked(post).mock.calls).toEqual([[expect.objectContaining({ category: CAT, title: expect.stringMatching(/^Logged G4ABC 20m/) })]]);
    stop();
    expect(await LB.logQso(fields)).toBe(true);
    expect(vi.mocked(post)).toHaveBeenCalledTimes(1);
  });

  it('a QSO the server refused: not told', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(JSON.stringify({ error: 'no' }), { status: 400 })),
    );
    expect(await LB.logQso(fields)).toBe(false);
    expect(got).toHaveLength(0);
  });

  it('the entry logged: told; an edited QSO saved: not', async () => {
    LB.wipe();
    LB.setField('CALL', 'G4ABC');
    LB.setDraft({ mode: 'USB', freqHz: 14_200_000 });
    expect(await LB.logEntry()).toBe(true);
    expect(posted.some((p) => p.method === 'POST' && p.path === '/api/log/qsos')).toBe(true);
    expect(got).toHaveLength(1);

    LB.edit({
      id: 1,
      book: BOOK.id,
      fields: { ...fields },
      updated_ms: 0,
    } as unknown as LB.QsoRow);
    expect(await LB.logEntry()).toBe(true);
    expect(posted.some((p) => p.method === 'PUT')).toBe(true);
    expect(got).toHaveLength(1);
  });

  it('the notification: who, where, band and mode, reports, frequency, logbook; a click opens the log', () => {
    const n = noteOf(
      {
        id: 3,
        book: 7,
        fields: {
          CALL: 'K1ABC',
          BAND: '20m',
          MODE: 'SSB',
          SUBMODE: 'USB',
          FREQ: '14.2106',
          RST_SENT: '59',
          RST_RCVD: '57',
          NAME: 'Bob',
          QTH: 'Boston',
          GRIDSQUARE: 'FN42',
          COUNTRY: 'United States',
        },
      } as unknown as LB.QsoRow,
      BOOK,
    );
    expect(n.category).toBe(CAT);
    expect(n.title).toMatch(/^Logged K1ABC 20m /);
    expect(n.body).toBe('United States · Bob, Boston · FN42 · sent 59, rcvd 57 · 14.211 MHz · in Main');
    expect(n.click).toEqual({
      label: 'Log',
      run: 'window.focus',
      args: { id: LB.WIN },
    });
  });

  it('only what the QSO has: no empty parts', () => {
    const n = noteOf(
      {
        id: 3,
        book: 7,
        fields: {
          CALL: 'K1ABC',
          BAND: '40m',
          MODE: 'CW',
          SRX_STRING: '001',
          STX_STRING: '014',
        },
      } as unknown as LB.QsoRow,
      null,
    );
    expect(n.title).toBe('Logged K1ABC 40m CW');
    expect(n.body).toBe('014 sent, 001 rcvd');
  });

  it('a category of its own, a toast with sound by default, the bell as its sound', () => {
    registerCategory();
    const c = N.category(CAT);
    expect(c.name).toBe('QSO logged');
    expect(c.delivery).toBe('toast');
    expect(c.sound).toBe(true);
    expect(N.chimeOf({ category: CAT, level: 'success' })).toBe('ding');
    // (others keep their level's)
    expect(N.chimeOf({ category: 'test', level: 'warn' })).toBe('warn');
  });
});
