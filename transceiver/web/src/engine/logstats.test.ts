import { describe, expect, it } from 'vitest';
import type { Entity } from './cty';
import { awards } from './awards';
import type * as LF from './logfields';
import * as S from './logstats';

const ent = (name: string, continent: string, cq: number, lat: number, lon: number, iso2 = ''): Entity => ({ name, iso2, prefix: '', continent, cq, itu: 0, lat, lon, utc: 0, wae: false });
const CTY: Record<string, Entity> = {
  K: ent('United States', 'NA', 5, 40, -100, 'us'),
  DL: ent('Fed. Rep. of Germany', 'EU', 14, 51, 10, 'de'),
  JA: ent('Japan', 'AS', 25, 36, 138, 'jp'),
  IT9: { ...ent('Sicily', 'EU', 15, 37.5, 14), wae: true },
  G: ent('England', 'EU', 14, 52.8, -1.5, 'gb'),
};
const lookup = (call: string): Entity | null => {
  const c = call.split('/').sort((a, b) => b.length - a.length)[0]!;
  for (const p of ['IT9', 'DL', 'JA', 'K', 'G']) if (c.startsWith(p)) return CTY[p]!;
  return null;
};

let id = 0;
/** A QSO's fields at `t` (ISO), on `band` in `mode`. */
const row = (t: string, call: string, band = '20m', mode = 'FT8', more: Record<string, string> = {}) => {
  const d = new Date(t);
  const ymd = d.toISOString().slice(0, 10).replace(/-/g, '');
  const hms = d.toISOString().slice(11, 19).replace(/:/g, '');
  return { id: ++id, fields: { CALL: call, QSO_DATE: ymd, TIME_ON: hms, BAND: band, MODE: mode, ...more } };
};

describe('the logbook read for counting', () => {
  it("each QSO's country, square, distance, reports; the logbook's firsts and dupes, oldest first", () => {
    const qs = S.read(
      [
        row('2026-12-02T10:00:00Z', 'DL1ABC', '20m', 'FT8', { GRIDSQUARE: 'JO31', RST_SENT: '-10', RST_RCVD: '+02' }),
        row('2026-12-01T09:00:00Z', 'K1ABC/P', '20m', 'CW', { RST_SENT: '579', RST_RCVD: '599' }),
        row('2026-12-03T11:00:00Z', 'DL1ABC', '20m', 'FT8'),
        row('2026-12-03T12:00:00Z', 'DL1ABC', '40m', 'FT8'),
        row('2026-12-04T12:00:00Z', 'IT9XYZ', '40m', 'USB', { GRIDSQUARE: 'JM77' }),
        row('2026-12-04T12:30:00Z', 'NOCALL-NO-TIME', '40m', 'USB', { TIME_ON: '' }),
      ],
      lookup,
      'IO86ha',
    );
    expect(qs.map((q) => q.call)).toEqual(['K1ABC/P', 'DL1ABC', 'DL1ABC', 'DL1ABC', 'IT9XYZ']);
    const [k, dl, dl2, dl40, it9] = qs as [S.Q, S.Q, S.Q, S.Q, S.Q];
    expect([k.group, k.sent, k.rcvd, k.db]).toEqual(['CW', 7, 9, false]);
    expect([dl.sent, dl.rcvd, dl.db, dl.square, dl.exact, dl.cont]).toEqual([-10, 2, true, 'JO31', true, 'EU']);
    expect(dl.km).toBeGreaterThan(700);
    expect(dl.km).toBeLessThan(900);
    // (no square: by their country's middle, not counted as exact)
    expect([k.exact, Number.isFinite(k.km)]).toEqual([false, true]);
    // Sicily is WAE only: Italy for DXCC
    expect(it9.dxcc).toBe('Italy');
    expect(qs.map((q) => q.firstCall)).toEqual([true, true, false, false, true]);
    expect(qs.map((q) => q.firstDxcc)).toEqual([true, true, false, false, true]);
    expect([dl2.dupe, dl40.dupe]).toEqual([true, false]);
  });

  it('dupes by the logbook’s rule and time', () => {
    const rows = [row('2026-12-01T10:00:00Z', 'DL1ABC', '80m', 'RTTY'), row('2026-12-01T10:30:00Z', 'DL1ABC', '80m', 'PSK63'), row('2026-12-01T11:00:00Z', 'DL1ABC', '80m', 'RTTY'), row('2026-12-08T11:00:00Z', 'DL1ABC', '80m', 'PSK31')];
    const d = (...a: [] | [{ rule: LF.DupeRule; hours: number }]) => S.read(rows, lookup, '', ...a).map((q) => q.dupe);
    expect(d()).toEqual([false, true, true, true]);
    expect(d({ rule: 'band-each', hours: 0 })).toEqual([false, false, true, true]);
    expect(d({ rule: 'band-each', hours: 12 })).toEqual([false, false, true, false]);
  });

  it('WPX prefixes', () => {
    const p = (c: string) => S.wpxPrefix(c);
    expect(['K1ABC', 'DL3MIB', 'OH80AG', '2E0XYZ', 'M9PSY', 'RAEM', '3DA0RU'].map(p)).toEqual(['K1', 'DL3', 'OH80', '2E0', 'M9', 'RA0', '3DA0']);
    // (the CQ WPX rules' own examples, and the letters they say are no prefix)
    expect(['PA/N8BJQ', 'XEFTJW', 'LY1000A', 'HG19A', 'N8BJQ/E', 'N8BJQ/J', 'N8BJQ/MM'].map(p)).toEqual(['PA0', 'XE0', 'LY1000', 'HG19', 'N8', 'N8', 'N8']);
    expect(p('M/K1ABC')).toBe('M0');
    expect(['K1ABC/4', 'DL/K1ABC', 'VP2E/K1ABC', 'K1ABC/P', 'G4ABC/QRP', 'PA/G4ABC/P'].map(p)).toEqual(['K4', 'DL0', 'VP2E', 'K1', 'G4', 'PA0']);
  });

  it('reports: dB, an RST’s S figure, nothing', () => {
    expect([S.report('-10', true), S.report('+05', true), S.report('599', true)]).toEqual([-10, 5, NaN]);
    expect([S.report('579', false), S.report('59', false), S.report('', false), S.report('-10', false)]).toEqual([7, 9, NaN, NaN]);
  });
});

describe('time', () => {
  it('a step for a span: a contest’s hours, a year’s months', () => {
    const H = 3_600_000;
    expect([S.autoStep(4 * H), S.autoStep(48 * H), S.autoStep(30 * 24 * H), S.autoStep(400 * 24 * H), S.autoStep(5 * 365 * 24 * H)]).toEqual(['10m', 'hour', 'day', 'month', 'year']);
  });

  it('steps start where they should (weeks on Monday) and follow on', () => {
    const t = Date.UTC(2026, 11, 17, 13, 47); // a Thursday
    expect(new Date(S.stepStart(t, 'week')).toISOString()).toBe('2026-12-14T00:00:00.000Z');
    expect(new Date(S.stepStart(t, 'month')).toISOString()).toBe('2026-12-01T00:00:00.000Z');
    expect(new Date(S.stepNext(S.stepStart(t, 'month'), 'month')).toISOString()).toBe('2027-01-01T00:00:00.000Z');
    expect(new Date(S.stepStart(t, '10m')).toISOString()).toBe('2026-12-17T13:40:00.000Z');
    expect(S.stepLabel(S.stepStart(t, 'hour'), 'hour', true)).toBe('17 Dec 13:00–14:00Z');
  });

  it('a timeline: every step, empty ones too, the QSOs by mode group', () => {
    const qs = S.read([row('2026-12-01T00:10:00Z', 'K1A', '20m', 'FT8'), row('2026-12-01T00:20:00Z', 'K2B', '20m', 'CW'), row('2026-12-01T02:05:00Z', 'K1A', '40m', 'USB')], lookup, '');
    const tl = S.timeline(qs, Date.UTC(2026, 11, 1), Date.UTC(2026, 11, 1, 3), 'hour');
    expect(tl.map((b) => b.n)).toEqual([2, 0, 1]);
    expect(tl[0]!.by).toEqual([1, 1, 0]);
    expect(tl.map((b) => b.fresh)).toEqual([2, 0, 0]);
  });

  it('rates: the best 10 and 60 minutes, operating time with 30-minute breaks off', () => {
    const rows = [];
    // 12 QSOs a minute apart, a 45-minute break, then 3
    for (let i = 0; i < 12; i++) rows.push(row(new Date(Date.UTC(2026, 11, 1, 0, i)).toISOString(), `K${i}A`));
    for (let i = 0; i < 3; i++) rows.push(row(new Date(Date.UTC(2026, 11, 1, 0, 56 + i)).toISOString(), `K${i}B`));
    const qs = S.read(rows, lookup, '');
    expect(S.bestRate(qs, 600_000).n).toBe(10);
    expect(S.bestRate(qs, 3_600_000).n).toBe(15);
    const on = S.onTime(qs);
    expect(on.breaks).toHaveLength(1);
    expect(on.onMs).toBe(13 * 60_000);
    const roll = S.rollingRate(qs, Date.UTC(2026, 11, 1), Date.UTC(2026, 11, 1, 1));
    expect(roll.find((r) => r.t === Date.UTC(2026, 11, 1, 1))?.rate).toBe(15);
  });

  it('running totals start from what was worked before the period', () => {
    const qs = S.read([row('2026-11-01T00:00:00Z', 'DL1A', '20m', 'FT8', { GRIDSQUARE: 'JO31' }), row('2026-12-01T00:00:00Z', 'JA1A', '20m', 'FT8', { GRIDSQUARE: 'PM95' }), row('2026-12-02T00:00:00Z', 'DL2B', '20m', 'FT8', { GRIDSQUARE: 'JO31' })], lookup, '');
    const shown = qs.slice(1);
    expect(S.cumulative(qs, shown)).toEqual([
      { t: shown[0]!.t, qsos: 1, dxcc: 2, squares: 2 },
      { t: shown[1]!.t, qsos: 2, dxcc: 2, squares: 2 },
    ]);
  });
});

describe('counts', () => {
  const qs = S.read(
    [
      row('2026-12-01T00:00:00Z', 'DL1A', '20m', 'FT8', { GRIDSQUARE: 'JO31', RST_SENT: '-10', RST_RCVD: '-4' }),
      row('2026-12-01T01:00:00Z', 'DL2B', '40m', 'FT8', { GRIDSQUARE: 'JO62', RST_SENT: '-15', RST_RCVD: '-15' }),
      row('2026-12-01T02:00:00Z', 'JA1A', '20m', 'CW', { GRIDSQUARE: 'PM95' }),
      row('2026-12-01T03:00:00Z', 'JA1A', '20m', 'CW'),
      row('2026-12-01T03:30:00Z', 'K1ABC', '15m', 'FT8', { RST_SENT: '+01', RST_RCVD: '-03' }),
    ],
    lookup,
    'IO86ha',
  );

  it('the headline figures', () => {
    const k = S.kpis(qs);
    expect([k.qsos, k.stations, k.dxcc, k.squares, k.continents, k.zones, k.dupes, k.activeDays]).toEqual([5, 4, 3, 3, ['EU', 'AS', 'NA'], 3, 1, 1]);
    expect(k.best?.call).toBe('JA1A');
  });

  it('band by mode, band by hour, the band summary', () => {
    expect(S.bandByMode(qs)).toEqual({ rows: ['40m', '20m', '15m'], cols: ['FT8', 'CW'], cells: [[1, 0], [1, 2], [1, 0]] });
    expect(S.bandByHour(qs).cells[1]!.slice(0, 4)).toEqual([1, 0, 1, 1]);
    expect(S.bandSummary(qs).find((b) => b.band === '20m')).toMatchObject({ qsos: 3, dxcc: 2, zones: 2, prefixes: 2, dupes: 1 });
  });

  it('countries, distance, bearing, stations', () => {
    expect(S.countries(qs).map((c) => [c.dxcc, c.n, c.bands])).toEqual([
      ['Fed. Rep. of Germany', 2, ['40m', '20m']],
      ['Japan', 2, ['20m']],
      ['United States', 1, ['15m']],
    ]);
    // three with squares: JO31 (about 800 km), JO62 (Berlin, about 1,100), Japan (about 9,000)
    expect(S.byDistance(qs)).toEqual([0, 1, 1, 0, 0, 0, 1, 0, 0]);
    expect(S.byBearing(qs).reduce((a, b) => a + b, 0)).toBe(3);
    expect(S.byBearing(qs, true).reduce((a, b) => a + b, 0)).toBe(5);
    expect(S.stations(qs)[0]).toMatchObject({ call: 'JA1A', n: 2 });
  });

  it('signals: how they heard me against how I heard them, by band', () => {
    expect(S.reportBalance(qs)).toEqual([
      { band: '40m', diff: 0, n: 1, rcvd: -15, sent: -15 },
      { band: '20m', diff: 6, n: 1, rcvd: -4, sent: -10 },
      { band: '15m', diff: -4, n: 1, rcvd: -3, sent: 1 },
    ]);
    expect(S.reportHist([-24, -10, -9, 0, 30]).filter((b) => b.n).map((b) => [b.from, b.n])).toEqual([
      [-24, 1],
      [-12, 1],
      [-9, 1],
      [0, 1],
      [18, 1],
    ]);
  });

  it('awards: DXCC band slots, firsts', () => {
    const s = S.dxccSlots(qs);
    expect(s.slots).toBe(4);
    expect(s.rows[0]).toMatchObject({ dxcc: 'Fed. Rep. of Germany', slots: 2 });
    expect(S.firsts(qs).map((f) => [f.q.call, f.what])).toEqual([
      ['K1ABC', ['DXCC', 'continent', 'zone 5']],
      ['JA1A', ['DXCC', 'continent', 'zone 25']],
      ['DL1A', ['DXCC', 'continent', 'zone 14']],
    ]);
  });

  it('awards: worked, and confirmed by a card or LoTW', () => {
    const more = S.read(
      [
        row('2026-12-01T00:00:00Z', 'DL1A', '20m', 'FT8', { LOTW_QSL_RCVD: 'Y' }),
        row('2026-12-01T01:00:00Z', 'K1A', '20m', 'CW', { STATE: 'MA', QSL_RCVD: 'N' }),
        row('2026-12-01T02:00:00Z', 'K2B', '20m', 'CW', { STATE: 'NY', QSL_RCVD: 'V' }),
      ],
      lookup,
      '',
    );
    const a = Object.fromEntries(awards(more).map((x) => [x.id, [x.worked, x.confirmed, x.of]]));
    expect(a).toEqual({
      dxcc: [2, 2, 340],
      challenge: [2, 2, 1000],
      '5bdxcc': [2, 2, 500],
      waz: [2, 2, 40],
      '5bwaz': [2, 2, 200],
      wac: [2, 2, 6],
      ituz: [0, 0, 70],
      wae: [1, 1, 73],
      was: [2, 1, 50],
      '5bwas': [2, 1, 250],
      grids: [0, 0, 0],
      wpx: [3, 2, 0],
    });
    // (no US states worked: no WAS)
    expect(awards(qs).map((x) => x.id)).toEqual(['dxcc', 'challenge', '5bdxcc', 'waz', '5bwaz', 'wac', 'ituz', 'wae', 'grids', 'wpx']);
  });

  it('the period shown, the band and mode', () => {
    expect(S.filtered(qs, { fromMs: 0, toMs: Infinity, band: '20m', mode: '' })).toHaveLength(3);
    expect(S.filtered(qs, { fromMs: 0, toMs: Infinity, band: '', mode: 'CW' })).toHaveLength(2);
    expect(S.filtered(qs, { fromMs: 0, toMs: Infinity, band: '', mode: 'DG' })).toHaveLength(3);
    const [a, b] = S.periodSpan('all', qs, 0, { from: '', to: '' });
    expect([a, b]).toEqual([qs[0]!.t, qs[4]!.t + 1]);
    expect(S.periodSpan('custom', qs, 0, { from: '2026-12-01', to: '2026-12-01' })).toEqual([Date.UTC(2026, 11, 1), Date.UTC(2026, 11, 2)]);
  });
});

describe('export', () => {
  it('CSV: quoted where it must be, CRLF lines', () => {
    expect(S.toCsv(['Country', 'QSOs'], [['Korea, Republic of', 3], ['He said "hi"', NaN], [' x', 1.5]])).toBe('Country,QSOs\r\n"Korea, Republic of",3\r\n"He said ""hi""",\r\n" x",1.5\r\n');
  });

  it('ADIF: every field, lengths in bytes; a spreadsheet’s columns, the usual ones first', () => {
    const rows: S.Row[] = [
      { id: 1, fields: { CALL: 'K1ABC', QSO_DATE: '20261201', TIME_ON: '1200', NAME: 'Zoë', ZZZ: '' } },
      { id: 2, fields: { CALL: 'DL1A', QSO_DATE: '20261202', TIME_ON: '1300', CONTEST_ID: 'CQ-WW-CW' } },
    ];
    const a = S.toAdif(rows, 'test');
    expect(a).toMatch(/^hl2trx logbook: test\n<adif_ver:5>3\.1\.4 <programid:6>hl2trx <created_timestamp:15>\d{8} \d{6} <eoh>\n/);
    expect(a).toContain('<call:5>K1ABC <name:4>Zoë <qso_date:8>20261201 <time_on:4>1200 <eor>\n');
    expect(a).not.toContain('zzz');
    expect(S.qsoTable(rows)).toEqual({
      head: ['QSO_DATE', 'TIME_ON', 'CALL', 'NAME', 'CONTEST_ID'],
      rows: [
        ['20261201', '1200', 'K1ABC', 'Zoë', ''],
        ['20261202', '1300', 'DL1A', '', 'CQ-WW-CW'],
      ],
    });
  });
});

describe('references: parks, summits, areas, islands, others', () => {
  it('a field split as a two-fer is: commas, spaces around them, capitals, each once', () => {
    expect(S.splitRefs(' us-0001 , US-0002,,us-0001 ')).toEqual(['US-0001', 'US-0002']);
    expect(S.splitRefs('')).toEqual([]);
    expect(S.splitRefs(undefined)).toEqual([]);
    expect(S.refsOf({ POTA_REF: 'K-0001,K-0002', SOTA_REF: ' w7a/ma-001 ', SIG: 'wca', SIG_INFO: 'g-00123', MY_WWFF_REF: 'gff-0001' }, false)).toEqual({
      pota: ['K-0001', 'K-0002'],
      sota: ['W7A/MA-001'],
      sig: ['WCA: G-00123'],
    });
    expect(S.refsOf({ MY_WWFF_REF: 'gff-0001', MY_IOTA: 'eu-005', MY_SIG: '' }, true)).toEqual({ wwff: ['GFF-0001'], iota: ['EU-005'] });
    expect(S.refsOf({ SIG_INFO: 'g-00123' }, false)).toEqual({});
    expect(S.refsOf({ SIG: 'wab' }, false)).toEqual({ sig: ['WAB: '] });
  });

  it('each reference worked: its QSOs, bands, first and last, confirmed', () => {
    const qs = S.read(
      [
        row('2026-12-01T10:00:00Z', 'K1ABC', '20m', 'SSB', { POTA_REF: 'US-0001,US-0002' }),
        row('2026-12-02T10:00:00Z', 'K2ABC', '40m', 'CW', { POTA_REF: 'US-0001', QSL_RCVD: 'Y' }),
        row('2026-12-02T23:59:00Z', 'G4ABC', '40m', 'CW', { MY_POTA_REF: 'GB-0001' }),
        row('2026-12-03T00:01:00Z', 'G4ABC', '40m', 'CW', { MY_POTA_REF: 'GB-0001' }),
        row('2026-12-03T00:02:00Z', 'G4ABC/P', '20m', 'CW', { MY_POTA_REF: 'GB-0001' }),
      ],
      lookup,
      'IO86',
    );
    const w = S.refsWorked(qs);
    expect([...w.keys()]).toEqual(['pota']);
    const day = (s: string) => Date.parse(s);
    expect(w.get('pota')).toEqual([
      { ref: 'US-0001', qsos: 2, bands: ['20m', '40m'], first: day('2026-12-01T10:00:00Z'), last: day('2026-12-02T10:00:00Z'), confirmed: true },
      { ref: 'US-0002', qsos: 1, bands: ['20m'], first: day('2026-12-01T10:00:00Z'), last: day('2026-12-01T10:00:00Z'), confirmed: false },
    ]);
  });

  it('a reference confirmed by a card or LoTW (Y, not V); SIG by eQSL too', () => {
    const qs = S.read(
      [
        row('2026-12-01T10:00:00Z', 'K1ABC', '20m', 'SSB', { POTA_REF: 'US-0001', QSL_RCVD: 'V' }),
        row('2026-12-01T11:00:00Z', 'K2ABC', '20m', 'SSB', { POTA_REF: 'US-0002', EQSL_QSL_RCVD: 'Y' }),
        row('2026-12-01T12:00:00Z', 'K3ABC', '20m', 'SSB', { POTA_REF: 'US-0003', LOTW_QSL_RCVD: 'Y' }),
        row('2026-12-01T13:00:00Z', 'K4ABC', '20m', 'SSB', { SIG: 'WAB', SIG_INFO: 'SK45', EQSL_QSL_RCVD: 'Y' }),
      ],
      lookup,
      'IO86',
    );
    const w = S.refsWorked(qs);
    expect(w.get('pota')!.map((r) => [r.ref, r.confirmed])).toEqual([
      ['US-0001', false],
      ['US-0002', false],
      ['US-0003', true],
    ]);
    expect(w.get('sig')!.map((r) => r.confirmed)).toEqual([true]);
  });
});

describe('IOTA references', () => {
  it('only an island group as IOTA writes one', () => {
    expect(S.refsOf({ IOTA: ' eu-005 ' }, false).iota).toEqual(['EU-005']);
    for (const bad of ['EU-5', 'EU005', 'XX-001', 'England']) expect(S.refsOf({ IOTA: bad }, false).iota).toBeUndefined();
  });
});
