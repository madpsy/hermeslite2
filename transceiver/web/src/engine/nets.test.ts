import { describe, expect, it } from 'vitest';
import * as N from './nets';

const iso = (ms: number | null) => (ms === null ? null : new Date(ms).toISOString().slice(0, 16));
const at = (s: string) => Date.parse(s);
const net = (p: Partial<N.Net>): N.Net => ({ ...N.blank(at('2025-01-01T00:00Z'), 'Etc/UTC'), name: 'Net', ...p });

describe('net recurrence', () => {
  it('reads and writes rules', () => {
    expect(N.parseRule('FREQ=WEEKLY;BYDAY=TU,TH,TU')).toMatchObject({ freq: 'weekly', interval: 1, weekdays: [2, 4] });
    expect(N.parseRule('freq=monthly;interval=2;byday=-1we')).toMatchObject({ freq: 'monthly', interval: 2, monthlyOrdinal: -1, monthlyWeekday: 3 });
    expect(N.parseRule('FREQ=MONTHLY;BYDAY=WE').freq).toBeNull();
    expect(N.parseRule('FREQ=YEARLY').freq).toBeNull();
    expect(N.parseRule('FREQ=DAILY;INTERVAL=0').interval).toBe(1);
    expect(N.makeRule('weekly', 2, [4, 2], 0, 0)).toBe('FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH');
    expect(N.makeRule('monthly', 1, [], -1, 7)).toBe('FREQ=MONTHLY;BYDAY=-1SU');
    expect(N.makeRule('daily', 1, [], 0, 0)).toBe('FREQ=DAILY');
    expect(N.makeRule('once', 3, [], 0, 0)).toBe('');
  });

  it('describes rules', () => {
    expect(N.describeRule('')).toBe('Once');
    expect(N.describeRule('FREQ=DAILY')).toBe('Daily');
    expect(N.describeRule('FREQ=DAILY;INTERVAL=3')).toBe('Every 3 days');
    expect(N.describeRule('FREQ=WEEKLY;BYDAY=TU')).toBe('Weekly on Tuesday');
    expect(N.describeRule('FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR')).toBe('Every 2 weeks on Monday, Friday');
    expect(N.describeRule('FREQ=MONTHLY;BYDAY=2TU')).toBe('Monthly on the second Tuesday');
    expect(N.describeRule('FREQ=MONTHLY;INTERVAL=3;BYDAY=-1SU')).toBe('Every 3 months on the last Sunday');
    expect(N.describeRule('nonsense')).toBe('');
  });

  it('finds the nth weekday of a month', () => {
    // (January 2025: Wednesday the 1st)
    expect(N.dateText(N.nthWeekday(2025, 1, 5, 5)!)).toBe('2025-01-31');
    expect(N.nthWeekday(2025, 2, 5, 5)).toBeNull();
    expect(N.dateText(N.nthWeekday(2025, 1, 3, -1)!)).toBe('2025-01-29');
    expect(N.dateText(N.nthWeekday(2025, 1, 2, 2)!)).toBe('2025-01-14');
    expect(N.nthWeekday(2025, 1, 2, 6)).toBeNull();
  });

  it('the next time a net meets', () => {
    const w = net({ rrule: 'FREQ=WEEKLY;BYDAY=TU', timeOfDay: '20:00', timezone: 'Etc/UTC', startDate: '2025-01-01' });
    // Wednesday 1 January: the next Tuesday, the 7th.
    expect(iso(N.nextOccurrence(w, at('2025-01-01T12:00Z')))).toBe('2025-01-07T20:00');
    // On the day before it starts, and at the moment: strictly after.
    expect(iso(N.nextOccurrence(w, at('2025-01-07T19:59Z')))).toBe('2025-01-07T20:00');
    expect(iso(N.nextOccurrence(w, at('2025-01-07T20:00Z')))).toBe('2025-01-14T20:00');
    // Every 2 weeks from a start: the phase holds.
    const two = { ...w, rrule: 'FREQ=WEEKLY;INTERVAL=2;BYDAY=TU', startDate: '2025-01-14' };
    expect(iso(N.nextOccurrence(two, at('2025-01-01T00:00Z')))).toBe('2025-01-14T20:00');
    expect(iso(N.nextOccurrence(two, at('2025-01-15T00:00Z')))).toBe('2025-01-28T20:00');
    // Weekly with no days: the start's weekday.
    expect(iso(N.nextOccurrence({ ...w, rrule: 'FREQ=WEEKLY', startDate: '2025-01-03' }, at('2025-01-01T00:00Z')))).toBe('2025-01-03T20:00');
    // Monthly on the second Tuesday; every 3 days.
    expect(iso(N.nextOccurrence({ ...w, rrule: 'FREQ=MONTHLY;BYDAY=2TU' }, at('2025-01-15T00:00Z')))).toBe('2025-02-11T20:00');
    expect(iso(N.nextOccurrence({ ...w, rrule: 'FREQ=DAILY;INTERVAL=3', startDate: '2025-01-01' }, at('2025-01-02T00:00Z')))).toBe('2025-01-04T20:00');
    // Once: until it's gone by.
    const once = { ...w, rrule: '', startDate: '2025-03-01' };
    expect(iso(N.nextOccurrence(once, at('2025-01-01T00:00Z')))).toBe('2025-03-01T20:00');
    expect(N.nextOccurrence(once, at('2025-03-02T00:00Z'))).toBeNull();
    // Nonsense: none.
    expect(N.nextOccurrence({ ...w, timezone: 'Mars/Olympus' }, 0)).toBeNull();
    expect(N.nextOccurrence({ ...w, timeOfDay: '25:00' }, 0)).toBeNull();
    expect(N.nextOccurrence({ ...w, rrule: 'FREQ=MONTHLY;BYDAY=5FR', startDate: '' }, at('2025-02-01T00:00Z'))).not.toBeNull();
  });

  it('local times keep their hour across summer time', () => {
    const ny = net({ rrule: 'FREQ=DAILY', timeOfDay: '20:00', timezone: 'America/New_York', startDate: '2025-03-01' });
    expect(iso(N.nextOccurrence(ny, at('2025-03-08T12:00Z')))).toBe('2025-03-09T01:00');
    expect(iso(N.nextOccurrence(ny, at('2025-03-10T12:00Z')))).toBe('2025-03-11T00:00');
    // 02:30 on the morning the clocks go forward doesn't exist: an hour later.
    expect(iso(N.nextOccurrence({ ...ny, timeOfDay: '02:30' }, at('2025-03-09T00:00Z')))).toBe('2025-03-09T07:30');
    // London: GMT then BST.
    const ldn = { ...ny, timezone: 'Europe/London', timeOfDay: '19:00' };
    expect(iso(N.nextOccurrence(ldn, at('2025-03-29T00:00Z')))).toBe('2025-03-29T19:00');
    expect(iso(N.nextOccurrence(ldn, at('2025-03-31T00:00Z')))).toBe('2025-03-31T18:00');
    // The day counted in the net's zone: Tokyo's Tuesday 06:00 is Monday 21:00 UTC.
    const tk = net({ rrule: 'FREQ=WEEKLY;BYDAY=TU', timeOfDay: '06:00', timezone: 'Asia/Tokyo' });
    expect(iso(N.nextOccurrence(tk, at('2025-01-06T00:00Z')))).toBe('2025-01-06T21:00');
  });

  it('the soonest reminder, and its words', () => {
    const a = net({ id: 'a', rrule: 'FREQ=DAILY', timeOfDay: '20:00', reminderLeadMinutes: 10 });
    const b = net({ id: 'b', rrule: 'FREQ=DAILY', timeOfDay: '19:00', reminderLeadMinutes: 0, enabled: false });
    const c = net({ id: 'c', rrule: 'FREQ=DAILY', timeOfDay: '20:05', reminderLeadMinutes: 30 });
    const p = N.nextReminder([a, b, c], at('2025-01-01T12:00Z'))!;
    expect([p.index, iso(p.occurrence), iso(p.reminder)]).toEqual([2, '2025-01-01T20:05', '2025-01-01T19:35']);
    // Inside c's lead: its next is tomorrow's, a's is sooner.
    expect(N.nextReminder([a, b, c], at('2025-01-01T19:40Z'))!.index).toBe(0);
    expect(N.nextReminder([b], 0)).toBeNull();
    expect(N.headline(a, at('2025-01-01T20:00Z'), at('2025-01-01T19:50Z'))).toBe('Net starts in 10 min');
    expect(N.headline(a, at('2025-01-01T20:00Z'), at('2025-01-01T19:59:30Z'))).toBe('Net is starting now');
    expect(N.headline(a, at('2025-01-01T20:00Z'), at('2025-01-01T20:02Z'))).toBe('Net is on the air');
    expect(N.detail(a)).toBe('14.2500 MHz · USB');
  });

  it('fires each reminder once', () => {
    const a = net({ id: 'a', rrule: 'FREQ=DAILY', timeOfDay: '20:00', reminderLeadMinutes: 10 });
    const s = new N.Scheduler();
    const armed = N.nextReminder([a], at('2025-01-01T12:00Z'));
    expect(s.due([a], armed, at('2025-01-01T19:49Z'))).toEqual([]);
    expect(s.due([a], armed, at('2025-01-01T19:50:01Z')).map((x) => iso(x.occurrence))).toEqual(['2025-01-01T20:00']);
    expect(s.due([a], armed, at('2025-01-01T19:51Z'))).toEqual([]);
    expect(s.due([a], null, at('2025-01-01T19:51Z'))).toEqual([]);
  });
});

describe('net files', () => {
  it('exports and imports, keeping fields it does not use', () => {
    const a = net({ id: 'a', name: 'Tuesday 20 m', preset: { freq: 14.3, mode: 'USB', rxFilterLow: 100, rxFilterHigh: 2800, toneMode: 'CTCSS', toneValue: 88.5 } });
    const text = N.serialize([a], '2025-01-01T00:00:00Z');
    expect(JSON.parse(text)).toMatchObject({ format: 'hl2trx.nets', version: 1, exportedBy: 'hl2trx' });
    const r = N.parse(text);
    expect(r.errors).toEqual([]);
    expect(r.nets).toEqual([a]);
    // Another program's file, an id missing: taken, an id given.
    const other = N.parse(JSON.stringify({ format: 'x.netschedule', version: 1, nets: [{ name: 'B', rrule: 'FREQ=DAILY', preset: { freq: 7.2, mode: 'lsb' } }] }));
    expect(other.errors).toEqual([]);
    expect(other.nets[0]!.id).toMatch(/^[0-9a-f-]{36}$/);
    expect(other.nets[0]!.preset.mode).toBe('LSB');
    expect(other.nets[0]!.timeOfDay).toBe('20:00');
  });

  it('refuses what is wrong, saying where', () => {
    expect(N.parse('{').errors[0]).toMatch(/^Not JSON/);
    expect(N.parse('[]').errors).toEqual(['The file is not a net schedule']);
    expect(N.parse('{"format":"other","nets":[]}').errors).toEqual(['Unexpected format "other"']);
    expect(N.parse('{"version":2,"nets":[]}').errors[0]).toMatch(/newer/);
    expect(N.parse('{"nets":{}}').errors).toEqual(['The file has no list of nets']);
    const r = N.parse(JSON.stringify({ nets: [{ name: 'X', sourceUrl: 'javascript:alert(1)', preset: { mode: 'U S B' } }, 3] }));
    expect(r.errors).toEqual([
      'Net 1 (X): its source must be an http or https address',
      'Net 1 (X): preset.mode must be empty or at most 64 letters, digits, underscores, dots, slashes or hyphens',
      'Net 2 is not a net',
    ]);
    expect(r.nets).toEqual([]);
    expect(N.fromJson({ preset: { rxFilterLow: -99999, rxFilterHigh: 99999 } })!.preset).toMatchObject({ rxFilterLow: -12000, rxFilterHigh: 12000 });
  });

  it('merges an import as asked', () => {
    const a = net({ id: 'a', name: 'A' });
    const a2 = net({ id: 'a', name: 'A2' });
    const b = net({ id: 'b', name: 'B' });
    expect(N.clashes([a], [a2, b])).toBe(1);
    expect(N.merge([a], [a2, b], 'skip').map((n) => n.name)).toEqual(['A', 'B']);
    expect(N.merge([a], [a2, b], 'overwrite').map((n) => n.name)).toEqual(['A2', 'B']);
    const d = N.merge([a], [a2, b], 'duplicate');
    expect(d.map((n) => n.name)).toEqual(['A', 'A2', 'B']);
    expect(d[1]!.id).not.toBe('a');
  });

  it('kept in the session', () => {
    const m = new Map<string, string>();
    const s = { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) };
    expect(N.load(s)).toEqual([]);
    const a = net({ id: 'a' });
    N.save(s, [a]);
    expect(N.load(s)).toEqual([a]);
    m.set('hl2trx.nets', '{bad');
    expect(N.load(s)).toEqual([]);
    m.set('hl2trx.nets', JSON.stringify([{ id: '' }, 5, a]));
    expect(N.load(s)).toEqual([a]);
  });

  it('modes as the receiver has them', () => {
    expect(N.modeOf('DIGU', 14)).toBe('USB');
    expect(N.modeOf('CW', 7)).toBe('CWL');
    expect(N.modeOf('CW', 14)).toBe('CWU');
    expect(N.modeOf('NFM', 29.6)).toBe('FM');
    expect(N.modeOf('FDVL', 3.6)).toBe('LSB');
    expect(N.modeOf('DSTR', 145)).toBeNull();
    expect(N.validZone('Europe/London') && !N.validZone('') && !N.validZone('Nowhere/Land')).toBe(true);
  });
});
