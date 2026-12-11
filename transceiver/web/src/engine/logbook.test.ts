import { describe, expect, it } from 'vitest';
import * as LB from './logbook';
import * as P from './prefs';

const book = (id: number, station_call: string) => ({ id, name: `B${id}`, station_call }) as LB.Book;

describe("a session's logbook, by its callsign", () => {
  const books = [book(1, ''), book(2, 'MM3NDH'), book(3, 'GM9PSY')];
  const st = (call: string) => ({ ...LB.useLog.getState(), books, call });

  it('only its own callsign’s logbooks, or one for any callsign', () => {
    expect(books.map((b) => LB.forSession(b, 'MM3NDH'))).toEqual([true, true, false]);
    expect(books.map((b) => LB.forSession(b, 'mm3ndh '))).toEqual([true, true, false]);
    expect(books.map((b) => LB.forSession(b, ''))).toEqual([true, true, true]);
  });

  it('the chosen one while it is the session’s; else its callsign’s', () => {
    P.put('logBook', 3);
    expect(LB.activeBook(st('GM9PSY'))?.id).toBe(3);
    expect(LB.activeBook(st('MM3NDH'))?.id).toBe(2);
    expect(LB.activeBook(st('K1ABC'))?.id).toBe(1);
    expect(LB.callMismatch(st('GM9PSY'))).toBeNull();
    // none of its callsign, none for any: the chosen, said why it can't be logged into
    const only = [book(3, 'GM9PSY')];
    expect(LB.activeBook({ ...st('K1ABC'), books: only })?.id).toBe(3);
    expect(LB.callMismatch({ ...st('K1ABC'), books: only })).toContain('K1ABC');
  });
});
