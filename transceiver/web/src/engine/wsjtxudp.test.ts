import { describe, expect, it } from 'vitest';
import { UDP_DEFAULT, cleanUdp, sameUdp } from './wsjtxudp';

describe('the WSJT-X UDP setting', () => {
  it('is off, to 127.0.0.1:2237, unless the server says otherwise', () => {
    expect(cleanUdp(undefined)).toEqual(UDP_DEFAULT);
    expect(cleanUdp({ on: true, host: '239.255.0.1', port: 2238, id: 'HL2TRX-test' })).toEqual({ on: true, host: '239.255.0.1', port: 2238, id: 'HL2TRX-test' });
    expect(cleanUdp({ on: 'yes', host: '', port: 70000, id: 5 })).toEqual(UDP_DEFAULT);
  });
  it('is the same with spaces aside', () => {
    expect(sameUdp({ ...UDP_DEFAULT, id: ' x ' }, { ...UDP_DEFAULT, id: 'x' })).toBe(true);
    expect(sameUdp({ ...UDP_DEFAULT, on: true }, UDP_DEFAULT)).toBe(false);
    expect(sameUdp({ ...UDP_DEFAULT, port: 2238 }, UDP_DEFAULT)).toBe(false);
  });
});
