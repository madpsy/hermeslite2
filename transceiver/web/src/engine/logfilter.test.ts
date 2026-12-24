import { describe, expect, it } from 'vitest';
import { LOGGED_TO, UPLOADED_TO, chips } from './logfilter';
import { LOGGERS, SERVICES } from './uploads';
import * as F from './logfilter';

const c = (field: string, op: F.Op, value = ''): F.Cond => ({ field, op, value });

describe('filters built by clicking', () => {
  it('a value clicked is in, clicked again out; none left, no condition; is not stays is not', () => {
    const one = F.toggled(undefined, 'band', '20m');
    expect(one).toEqual([c('band', 'is', '20m')]);
    const two = F.toggled(one[0], 'band', '40m');
    expect(two).toEqual([c('band', 'is', '20m,40m')]);
    expect(F.toggled(two[0], 'band', '20m')).toEqual([c('band', 'is', '40m')]);
    expect(F.toggled(one[0], 'band', '20m')).toEqual([]);
    expect(F.toggled(c('mode', 'not', 'CW'), 'mode', 'FT8')).toEqual([c('mode', 'not', 'CW,FT8')]);
    // (an entity's name can have a comma)
    expect(F.toggled(c('country', 'is', 'Bonaire, Curacao'), 'country', 'Fiji')).toEqual([c('country', 'is', 'Bonaire, Curacao|Fiji')]);
    expect(F.valuesOf(c('country', 'is', 'Bonaire, Curacao|Fiji'))).toEqual(['Bonaire, Curacao', 'Fiji']);
  });

  it("a field's conditions replaced where they were, added last, or taken off", () => {
    const all = [c('band', 'is', '20m'), c('date', 'from', '2026-01-01'), c('date', 'to', '2026-02-01'), c('cont', 'is', 'EU')];
    expect(F.withField(all, 'date', [c('date', 'from', '2025-01-01')])).toEqual([all[0], c('date', 'from', '2025-01-01'), all[3]]);
    expect(F.withField(all, 'date', [])).toEqual([all[0], all[3]]);
    expect(F.withField(all, 'cq', [c('cq', 'is', '14')])).toEqual([...all, c('cq', 'is', '14')]);
  });

  it('each said in a few words, both ends of a date in one chip, any ADIF field its own', () => {
    const say = (...x: F.Cond[]) => F.chips(x).map((y) => y.text);
    expect(say(c('date', 'from', '2026-01-01'), c('band', 'is', '20m,40m'), c('date', 'to', '2026-02-01'))).toEqual(['2026-01-01 to 2026-02-01', '20m, 40m']);
    expect(say(c('date', 'from', '2026-01-01'))).toEqual(['Since 2026-01-01']);
    expect(say(c('date', 'to', '2026-01-01'))).toEqual(['Until 2026-01-01']);
    expect(say(...F.dateConds('2026-01-01', '2026-01-01'))).toEqual(['2026-01-01']);
    expect(say(c('mode', 'not', 'PHONE,FT8'))).toEqual(['Not Phone, FT8']);
    expect(say(c('cont', 'not', 'EU'))).toEqual(['Not in Europe']);
    expect(say(c('confirmed', 'not', 'any'))).toEqual(['Not confirmed']);
    expect(say(c('confirmed', 'is', 'lotw,card'))).toEqual(['Confirmed by LoTW or QSL card']);
    expect(say(c('confirmed', 'not', 'award'))).toEqual(['Not confirmed by LoTW or a card']);
    expect(say(c('uploaded', 'not', 'eqsl'))).toEqual(['Not sent to eQSL']);
    expect(say(c('country', 'is', 'A|B|C|D|E'))).toEqual(['A, B, C +2']);
    expect(say(c('grid', 'empty'), c('call', 'has', 'K1'), c('cq', 'is', '14-16'), c('comment', 'has', 'a, b'))).toEqual(['No grid', 'Call has K1', 'CQ zone 14-16', 'Comment has “a, b”']);
    expect(say(c('TX_PWR', 'from', '50'), c('TX_PWR', 'to', '100'), c('STATE', 'filled'), c('MY_RIG', 'not', 'HL2'))).toEqual(['TX_PWR 50 or more', 'TX_PWR 100 or less', 'Has STATE', 'MY_RIG not HL2']);
    expect(F.chips([c('TX_PWR', 'from', '50'), c('band', 'is', '20m')]).map((x) => x.editor)).toEqual(['other', 'band']);
    // (a chip's cross takes off its own only)
    const both = [c('TX_PWR', 'from', '50'), c('TX_PWR', 'to', '100')];
    expect(F.without(both, F.chips(both)[0]!.conds)).toEqual([both[1]]);
  });

  it('the days of the spans offered', () => {
    const s = Object.fromEntries(F.spans(Date.UTC(2026, 0, 3, 23, 59)).map((x) => [x.label, [x.from, x.to]]));
    expect(s).toEqual({ Today: ['2026-01-03', ''], 'Last 7 days': ['2025-12-28', ''], 'Last 30 days': ['2025-12-05', ''], 'This year': ['2026-01-01', ''], 'Last year': ['2025-01-01', '2025-12-31'] });
  });
});

describe('filters kept by name', () => {
  const eu = [c('cont', 'is', 'EU')];
  it('kept, another of the name (whatever its case) replaced, in order of name', () => {
    const a = F.keep([], ' Europe ', eu);
    expect(a).toEqual([{ name: 'Europe', conds: eu }]);
    const b = F.keep(F.keep(a, 'Africa', [c('cont', 'is', 'AF')]), 'EUROPE', [c('band', 'is', '6m')]);
    expect(b.map((x) => x.name)).toEqual(['Africa', 'EUROPE']);
    expect(F.keep(a, '  ', eu)).toEqual(a);
    expect(F.keep(a, 'Nothing', [])).toEqual(a);
  });
  it('read back only as they should be', () => {
    expect(F.cleanSaved('x')).toBeUndefined();
    expect(F.cleanSaved([{ name: 'A', conds: [{ field: 'band', op: 'is', value: '20m' }, { field: "x'; DROP", op: 'is', value: '' }, { field: 'band', op: 'like', value: '' }, null] }, { name: 'B', conds: [] }, { name: '', conds: eu }, 7, { name: 'a', conds: eu }])).toEqual([
      { name: 'A', conds: [c('band', 'is', '20m')] },
    ]);
  });
});

describe('sent to', () => {
  it('any of the services and loggers there are, by name', () => {
    expect(LOGGED_TO.map((l) => l.id).sort()).toEqual(LOGGERS.map((l) => l.key as string).sort());
    expect(UPLOADED_TO.map((l) => l.id).sort()).toEqual(SERVICES.map((l) => l.key as string).sort());
    expect(chips([{ field: 'uploaded', op: 'not', value: 'cloudlog,lotw' }])[0]!.text).toBe('Not sent to Cloudlog or LoTW');
  });
});
