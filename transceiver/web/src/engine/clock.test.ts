import { describe, expect, it } from 'vitest';
import { apart, CLOCKS, errText, hostText, refsText, clocksOf, nextClock, readings, ServerClock, timeIn, toNext, zoneText, type ClockShown } from './clock';

const T = Date.UTC(2026, 11, 12, 23, 30, 5, 250);

describe('the top bar’s clock', () => {
  it('steps through each clock and each pair, at most two, and round again', () => {
    let c: ClockShown = 'utc';
    const seen = CLOCKS.map(() => (c = nextClock(c)));
    expect(c).toBe('utc');
    expect(new Set(seen).size).toBe(6);
    expect(CLOCKS.map((x) => clocksOf(x).length)).toEqual([1, 1, 1, 2, 2, 2]);
    expect(clocksOf('server+browser')).toEqual(['server', 'browser']);
  });

  it('tells all three, the server’s in its own zone', () => {
    const [utc, server, browser] = readings(T, 2000, 'Asia/Tokyo');
    expect([utc!.time, utc!.date, utc!.zone]).toEqual(['23:30:07', 'Sat 12 Dec', '']);
    expect([server!.time, server!.date, server!.zone]).toEqual(['08:30:07', 'Sun 13 Dec', 'Asia/Tokyo, UTC+9']);
    expect(browser!.time).toBe(timeIn(T, ''));
    expect(readings(T, null, '')[1]).toMatchObject({ time: '23:30:05', zone: 'time zone not known: UTC' });
    expect(timeIn(Date.UTC(2026, 0, 1, 0, 0, 0), 'UTC')).toBe('00:00:00');
  });

  it('follows summer time, and takes a zone it doesn’t know as UTC', () => {
    expect(zoneText(Date.UTC(2026, 6, 1), 'Europe/London')).toBe('Europe/London, UTC+1');
    expect(timeIn(Date.UTC(2026, 6, 1, 12), 'Europe/London')).toBe('13:00:00');
    expect(timeIn(Date.UTC(2026, 11, 1, 12), 'Europe/London')).toBe('12:00:00');
    expect(timeIn(T, 'Not/AZone')).toBe('23:30:05');
    expect(zoneText(T, 'Not/AZone')).toBe('UTC');
  });

  it('learns the server’s clock from the quickest answers', () => {
    const s = new ServerClock();
    expect(s.offset()).toBeNull();
    s.pong(40, 5020, 1040); // 4000 ahead
    s.pong(200, 5180, 1300); // held up on the way back: 3980
    expect(s.offset()).toBe(4000);
    s.pong(10, 7006, 3010); // quicker: 4001
    expect(s.offset()).toBe(4001);
    // A clock set: the new time at once.
    s.pong(60, 90_000, 5000);
    expect(s.offset()).toBe(85_030);
    s.pong(NaN, 1, 1);
    s.pong(5, 0, 1);
    expect(s.offset()).toBe(85_030);
  });

  it('says when the clocks are apart', () => {
    expect([null, 0, 999, -999].map(apart)).toEqual(['', '', '', '']);
    expect(apart(2340)).toBe('This browser’s clock is 2.3 s behind the server’s');
    expect(apart(-600_000)).toBe('This browser’s clock is 10 min ahead of the server’s');
    expect(apart(-7_200_000)).toMatch(/2 h ahead/);
  });

  it('turns over with the first clock to', () => {
    expect(toNext(1250, null)).toBe(752);
    expect(toNext(1250, 500)).toBe(252);
    expect(toNext(1250, -500)).toBe(252);
    expect(toNext(2000, 0)).toBe(1002);
  });
});

describe('the server computer’s clock', () => {
  it('errors in µs below a millisecond, else ms', () => {
    expect(errText(0.002)).toBe('±2 µs');
    expect(errText(0.0001)).toBe('±1 µs');
    expect(errText(0.603)).toBe('±603 µs');
    expect(errText(1.5)).toBe('±1.5 ms');
    expect(errText(12.4)).toBe('±12 ms');
  });
  it('says what the kernel says, warning when it isn’t synchronised or is far out', () => {
    expect(hostText(undefined, undefined)).toEqual(['Server’s clock: its computer doesn’t say whether it’s synchronised', false]);
    expect(hostText(false, undefined)[1]).toBe(true);
    expect(hostText(true, undefined)).toEqual(['Server’s clock: synchronised', false]);
    expect(hostText(true, 0.603)).toEqual(['Server’s clock: synchronised, ±603 µs (its computer’s estimate)', false]);
    expect(hostText(true, 250)[1]).toBe(true);
  });
  it('names the references timing the samples', () => {
    expect(refsText(['window', 'status'])).toBe('samples timed by stream frames, Tx status');
    expect(refsText([])).toBe('samples not timed (no references from the radio)');
  });
});
