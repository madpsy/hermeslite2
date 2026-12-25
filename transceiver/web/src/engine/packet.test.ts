import { describe, expect, it } from 'vitest';
import * as K from './packet';

describe('how a frame was got, in a word', () => {
  it('of what the receiver reports', () => {
    expect(K.howTag('+][AX25')).toEqual({ tag: '', title: 'AX.25, without error correction' });
    expect(K.howTag('--$+][-+-][AX25 1670').tag).toBe('');
    expect(K.howTag('F][IL2P BADCRC-3')).toMatchObject({ tag: 'bad CRC', title: expect.stringContaining('wrong') });
    expect(K.howTag('$][SINGLE AX25')).toMatchObject({ tag: 'repaired', title: expect.stringContaining('Bit recovery') });
    expect(K.howTag('#-][MEM AX25 1700')).toMatchObject({ tag: 'repaired', title: expect.stringContaining('repeats') });
    expect(K.howTag('F][FX25').tag).toBe('FX.25');
    expect(K.howTag('+][IL2P')).toEqual({ tag: 'IL2P', title: 'Sent as IL2P' });
    expect(K.howTag('--F][IL2P 1730][Q95-3')).toEqual({ tag: 'IL2P 3', title: 'Sent as IL2P: 3 bytes put right' });
    expect(K.howTag('F][IL2P-1').title).toBe('Sent as IL2P: 1 byte put right');
    expect(K.howTag('+][MPSK][Err: 0 dF: -1.2').tag).toBe('');
    expect(K.howTag('+][MPSK][Err: 2 dF: 1.2')).toEqual({ tag: 'FEC 2', title: 'With the modem’s own error correction: 2 bytes put right' });
    expect(K.howTag('ARDOP').tag).toBe('');
    expect(K.howTag('+][RUH').tag).toBe('');
    expect(K.howTag('$][RUH').tag).toBe('repaired');
    expect(K.howTag('').tag).toBe('');
  });
});

describe('whether there’s a radio to say it to', () => {
  it('only the one the session has, and only signed in', () => {
    const of = (connected: boolean, access: string, bound: number | null) => K.radioOf({ connected, access, bound });
    expect(of(true, 'full', null)).toBeNull();
    expect([of(true, 'full', 0), of(true, 'full', 3)]).toEqual([0, 3]);
    expect([of(true, 'listen', 3), of(false, 'full', 3)]).toEqual([null, null]);
  });
});

describe('a frame to read', () => {
  it('bytes and hex', () => {
    expect(K.toHex(Uint8Array.of(0, 10, 255))).toBe('000aff');
    expect([...K.toBytes('000aff')]).toEqual([0, 10, 255]);
    expect(K.hexRows(`${'41'.repeat(16)}00ff42`)).toEqual([`000  ${Array(16).fill('41').join(' ')}  AAAAAAAAAAAAAAAA`, `010  ${'00 FF 42'.padEnd(47)}  ··B`]);
  });
  it('on one line: line ends a space, other control characters seen for what they are', () => {
    expect(K.oneLine('Hello\r\nthere\r')).toBe('Hello there');
    expect(K.oneLine('a\x00\x1bb')).toBe('a··b');
    expect(K.oneLine('73 — é')).toBe('73 — é');
  });
  it('what isn’t plain text says what it is', () => {
    expect([K.pidName(0xf0), K.pidName(null), K.pidName(0xcf), K.pidName(0xcc), K.pidName(0x42)]).toEqual(['', '', 'NET/ROM', 'IP', 'PID 42']);
  });
});
