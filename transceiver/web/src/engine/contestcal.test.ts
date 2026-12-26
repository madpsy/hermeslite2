import { afterEach, describe, expect, it, vi } from 'vitest';
import text from '../../public/cty/cty.dat?raw';
import * as K from './contestcal';
import * as C from './contest';
import * as cty from './cty';

const NOW = Date.UTC(2026, 11, 24, 12);
const iso = (s: [number, number][]) => s.map(([a, b]) => `${new Date(a).toISOString().slice(0, 16)}/${new Date(b).toISOString().slice(0, 16)}`);

describe('the feed’s times', () => {
  it('an hour, a weekend, to midnight, two sessions', () => {
    expect(iso(K.spans('0300Z-0400Z, Dec 24', NOW))).toEqual(['2026-12-24T03:00/2026-12-24T04:00']);
    expect(iso(K.spans('1500Z, Dec 26 to 1500Z, Dec 27', NOW))).toEqual(['2026-12-26T15:00/2026-12-27T15:00']);
    expect(iso(K.spans('0000Z-2400Z, Dec 26', NOW))).toEqual(['2026-12-26T00:00/2026-12-27T00:00']);
    expect(iso(K.spans('1300Z-1400Z, Dec 28 and 1900Z-2000Z, Dec 28', NOW))).toEqual(['2026-12-28T13:00/2026-12-28T14:00', '2026-12-28T19:00/2026-12-28T20:00']);
  });
  it('over the new year, either way', () => {
    expect(iso(K.spans('2300Z, Dec 31 to 0100Z, Jan 1', NOW))).toEqual(['2026-12-31T23:00/2027-01-01T01:00']);
    expect(iso(K.spans('0000Z-0100Z, Dec 31', Date.UTC(2027, 0, 1)))).toEqual(['2026-12-31T00:00/2026-12-31T01:00']);
  });
  it('anything else isn’t guessed at', () => {
    for (const s of ['', 'soon', '0300Z, Dec 24', '0400Z-0300Z, Dec 24', '0300Z-0400Z, Foo 24', '0300Z-0400Z, Dec 24 and later']) expect(K.spans(s, NOW), s).toEqual([]);
  });
});

it('names to CONTEST_IDs: every contest with rules here can be got to', () => {
  const names = {
    'CQ-WW-CW': 'CQ Worldwide DX Contest, CW', 'CQ-WW-SSB': 'CQ Worldwide DX Contest, SSB', 'CQ-WW-RTTY': 'CQ Worldwide DX Contest, RTTY', 'CQ-WPX-CW': 'CQ WW WPX Contest, CW', 'CQ-WPX-SSB': 'CQ WW WPX Contest, SSB',
    'CQ-WPX-RTTY': 'CQ WW RTTY WPX Contest', 'CQ-160-CW': 'CQ 160-Meter Contest, CW', 'CQ-160-SSB': 'CQ 160-Meter Contest, SSB', 'ARRL-DX-CW': 'ARRL Inter. DX Contest, CW', 'ARRL-DX-SSB': 'ARRL Inter. DX Contest, SSB',
    'ARRL-10': 'ARRL 10-Meter Contest', 'ARRL-160': 'ARRL 160-Meter Contest', 'ARRL-RTTY': 'ARRL RTTY Roundup', 'ARRL-SS-CW': 'ARRL Sweepstakes Contest, CW', 'ARRL-SS-SSB': 'ARRL Sweepstakes Contest, SSB',
    'ARRL-DIGI': 'ARRL Inter. Digital Contest', 'IARU-HF': 'IARU HF World Championship', 'WW-DIGI': 'World Wide Digi DX Contest',
    'RSGB-AFS-CW': 'RSGB AFS Contest, CW', 'RSGB-AFS-SSB': 'RSGB AFS Contest, SSB', 'RSGB-AFS-DATA': 'RSGB AFS Contest, Data',
  } as Record<string, string>;
  for (const id of C.RULES.flatMap((r) => r.ids)) expect(K.idOf(names[id]!)).toEqual({ id, known: true });
  // (a name like one of them, but another contest's, isn't taken for it)
  expect(K.idOf('CQ Worldwide DX Contest, FT8').known).toBe(false);
  expect(K.idOf('K1USN Slow Speed Test')).toEqual({ id: 'K1USN-SLOW-SPEED-TEST', known: false });
});

it('a logbook for one', () => {
  const t = cty.parse(text);
  const me = C.meOf('M0XYZ', 'IO91WM', '', (c) => cty.find(t, c));
  const at = Date.UTC(2026, 10, 28);
  expect(K.bookFor('CQ Worldwide DX Contest, CW', at, me)).toEqual({ name: 'CQ Worldwide DX Contest, CW 2026', station_call: 'M0XYZ', operator: '', my_grid: '', contest: 'CQ-WW-CW', settings: { exch: '14' } });
  expect(K.bookFor('World Wide Digi DX Contest', at, me).settings).toEqual({ exch: 'IO91' });
  expect(K.bookFor('ARRL Inter. DX Contest, CW', at, me).settings).toEqual({});
  expect(K.bookFor('YOTA Contest', at, null)).toMatchObject({ station_call: '', contest: 'YOTA-CONTEST', settings: {} });
});

describe('from the server', () => {
  afterEach(() => vi.unstubAllGlobals());
  it('its list, or why not', async () => {
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ items: [], at_ms: 0, error: 'x' })));
    expect((await K.load()).error).toBe('x');
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ error: 'sign in to use the logbook' }), { status: 403 }));
    await expect(K.load()).rejects.toThrow('sign in');
    vi.stubGlobal('fetch', async () => new Response('<html>', { status: 502 }));
    await expect(K.load()).rejects.toThrow('502');
  });
});
