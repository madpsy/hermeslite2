import { describe, expect, it } from 'vitest';
import { address, browser, did, lasted, place, tooMany, when, where, type Visit } from './visitors';

describe('who uses the server, in words', () => {
  it('names browsers and their systems', () => {
    const mac = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko)';
    expect(browser(`${mac} Chrome/143.0.0.0 Safari/537.36`)).toBe('Chrome on macOS');
    expect(browser('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0')).toBe('Edge on Windows');
    expect(browser('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Safari/605.1.15')).toBe('Safari on macOS');
    expect(browser('Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Mobile/15E148 Safari/604.1')).toBe('Safari on iPhone');
    expect(browser('Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/143.0 Mobile/15E148 Safari/604.1')).toBe('Chrome on iPhone');
    expect(browser('Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/29.0 Chrome/136.0.0.0 Mobile Safari/537.36')).toBe('Samsung Internet on Android');
    expect(browser('Mozilla/5.0 (X11; Linux x86_64; rv:146.0) Gecko/20100101 Firefox/146.0')).toBe('Firefox on Linux');
    expect(browser('curl/8.7.1')).toBe('curl');
    expect(browser('')).toBe('Not a browser it names');
    expect(browser('Mozilla/5.0 (Linux; U)')).toBe('A browser on Linux');
  });

  it('tells this computer, private networks and the internet apart', () => {
    for (const ip of ['127.0.0.1', '::1']) expect(place(ip)).toBe('here');
    for (const ip of ['10.0.0.1', '172.16.0.1', '172.31.9.9', '192.168.9.54', '169.254.0.1', 'fd12:3456::1', 'fe80::1']) expect(place(ip)).toBe('network');
    for (const ip of ['172.15.0.1', '172.32.0.1', '203.0.113.9', '2001:db8::1', '100.1.1.1']) expect(place(ip)).toBe('internet');
    expect([address('127.0.0.1'), address('0.0.0.0'), address('203.0.113.9')]).toEqual(['This computer', 'Unknown address', '203.0.113.9']);
    expect(where({ ip: '203.0.113.9', country: 'GB', tunnel: true })).toBe('GB · internet link');
    expect(where({ ip: '192.168.9.54', country: '', tunnel: false })).toBe('local network');
    expect(where({ ip: '203.0.113.9', country: '', tunnel: false })).toBe('internet');
    expect(where({ ip: '127.0.0.1', country: '', tunnel: false })).toBe('');
  });

  it('says what, when and for how long', () => {
    const v = { kind: 'session', session: 'Home', full: true, count: 1 } as Visit;
    expect(did(v)).toBe('Home');
    expect(did({ ...v, full: false })).toBe('Home (listening only)');
    expect(did({ ...v, kind: 'refused' })).toBe('Wrong password');
    expect(did({ ...v, kind: 'refused', count: 7 })).toBe('7 wrong passwords');
    expect(did({ ...v, kind: 'in' })).toMatch(/opened no session/);
    expect([0, 59_000, 720_000, 11_100_000, 7_200_000, 200_000_000].map(lasted)).toEqual(['0 s', '59 s', '12 min', '3 h 5 min', '2 h', '2 days']);
    const now = new Date(2026, 11, 12, 15, 0).getTime();
    expect(when(now - 3_600_000, now)).not.toMatch(/,/);
    expect(when(now - 86_400_000, now)).toMatch(/,/);
    expect(tooMany('300')).toMatch(/in 5 minutes/);
    expect(tooMany('42')).toMatch(/in 42 seconds/);
    expect(tooMany(null)).toMatch(/in 5 minutes/);
  });
});
