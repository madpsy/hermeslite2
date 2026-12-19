import { describe, expect, it } from 'vitest';
import * as W from './divpair';

const radio = (id: number, last: number, o: Partial<W.RadioLike> = {}): W.RadioLike => ({
  radioId: id,
  name: `HL2 ${id}`,
  mac: new Uint8Array([0x00, 0x1c, 0xc0, 0xa2, 0x13, last]),
  clockIn: 'crystal',
  clockOut: 'off',
  capabilities: 3,
  removed: false,
  ...o,
});
const A = radio(1, 0x67);
const B = radio(2, 0x70, { capabilities: 2 }); // (receive only)
const MAC_A = '00:1c:c0:a2:13:67';
const MAC_B = '00:1c:c0:a2:13:70';

describe('which radios qualify', () => {
  it('the toggle shows with two radios known, on the radio’s own receivers only', () => {
    expect(W.toggleShown([A, B], 1, false)).toBe(true);
    expect(W.toggleShown([A], 1, false)).toBe(false);
    expect(W.toggleShown([A, { ...B, removed: true }], 1, false)).toBe(false);
    expect(W.toggleShown([A, B], 1, true)).toBe(false); // (a remote receiver)
    expect(W.toggleShown([A, B], null, false)).toBe(false); // (no radio held)
    expect(W.toggleShown([{ ...A, removed: true }, B, radio(3, 1)], 1, false)).toBe(false); // (the radio held was removed)
    expect(W.toggleShown([A, B, radio(3, 1)], 1, false)).toBe(true);
  });

  it('the partners offered are the others, removed ones left out', () => {
    const C = radio(3, 1);
    expect(W.candidates([A, B, C, radio(4, 2, { removed: true })], 1).map((r) => r.radioId)).toEqual([2, 3]);
  });

  it('can transmit: capabilities bit 0', () => {
    expect(W.canTx(A)).toBe(true);
    expect(W.canTx(B)).toBe(false);
    expect(W.canTx({ capabilities: 1 })).toBe(true);
  });

  it('a radio’s pair: from div_pairs either way round, else diversity_with, else none', () => {
    const pairs = [{ radioA: 2, radioB: 1, wiring: 'gpsdo' }];
    expect(W.pairOf(pairs, [A, B], 1)).toEqual({ partner: 2, wiring: 'gpsdo' });
    expect(W.pairOf(pairs, [A, B], 2)).toEqual({ partner: 1, wiring: 'gpsdo' });
    expect(W.pairOf([], [{ ...A, diversityWith: 2 }, B], 1)).toEqual({ partner: 2, wiring: '' });
    expect(W.pairOf([], [A, B], 1)).toBeNull();
    expect(W.pairOf(pairs, [A, B], null)).toBeNull();
    expect(W.pairOf([{ radioA: 1, radioB: 1, wiring: 'none' }], [A, B], 1)).toBeNull();
  });
});

describe('DivPairSet’s wiring strings', () => {
  it('each wiring as the server reads it, MACs lower case with colons', () => {
    expect(W.wiringString({ kind: 'hl2', from: 1 }, [A, B])).toBe(`hl2:${MAC_A}`);
    expect(W.wiringString({ kind: 'hl2', from: 2 }, [A, B])).toBe(`hl2:${MAC_B}`);
    expect(W.wiringString({ kind: 'gpsdo' }, [A, B])).toBe('gpsdo');
    expect(W.wiringString({ kind: 'gpsdo-via', via: 2 }, [A, B])).toBe(`gpsdo:${MAC_B}`);
    expect(W.wiringString({ kind: 'none' }, [A, B])).toBe('none');
  });

  it('read back for the pair, whatever the case or separator; another radio’s MAC is not this pair’s', () => {
    for (const w of W.wirings(A, B)) expect(W.parseWiring(W.wiringString(w, [A, B]), A, B)).toEqual(w);
    expect(W.parseWiring('HL2:00-1C-C0-A2-13-70', A, B)).toEqual({ kind: 'hl2', from: 2 });
    expect(W.parseWiring('gpsdo:00:1c:c0:a2:13:99', A, B)).toBeNull();
    expect(W.parseWiring('nonsense', A, B)).toBeNull();
    expect(W.parseWiring('', A, B)).toBeNull();
  });

  it('six choices, each different', () => {
    const ws = W.wirings(A, B);
    expect(ws).toHaveLength(6);
    for (const [i, x] of ws.entries()) for (const [j, y] of ws.entries()) expect(W.sameWiring(x, y)).toBe(i === j);
  });
});

describe('the clock settings a wiring needs', () => {
  it('A’s CL2 into B’s CL1: A outputs 76.8 MHz, B takes it', () => {
    expect(W.clockChanges({ kind: 'hl2', from: 1 }, A, B)).toEqual([
      { radioId: 1, name: 'HL2 1', clockIn: 'crystal', clockOut: '76.8m', was: { clockIn: 'crystal', clockOut: 'off' } },
      { radioId: 2, name: 'HL2 2', clockIn: '76.8m', clockOut: 'off', was: { clockIn: 'crystal', clockOut: 'off' } },
    ]);
  });

  it('a feeder fed from elsewhere keeps its own input (a chain)', () => {
    const ch = W.clockChanges({ kind: 'hl2', from: 1 }, { ...A, clockIn: '76.8m' }, B);
    expect(ch.map((c) => [c.radioId, c.clockIn, c.clockOut])).toEqual([
      [1, '76.8m', '76.8m'],
      [2, '76.8m', 'off'],
    ]);
  });

  it('a feeder on 10 MHz keeps it', () => {
    expect(W.clockFor({ kind: 'hl2', from: 1 }, { ...A, clockIn: '10m' }, B)).toEqual({ clockIn: '10m', clockOut: '76.8m' });
  });

  it('GPSDO into both: both CL1s 10 MHz in, CL2s as they were', () => {
    const ch = W.clockChanges({ kind: 'gpsdo' }, { ...A, clockOut: '10m' }, B);
    expect(ch.map((c) => [c.radioId, c.clockIn, c.clockOut])).toEqual([
      [1, '10m', '10m'],
      [2, '10m', 'off'],
    ]);
  });

  it('GPSDO into one, its CL2 into the other', () => {
    const ch = W.clockChanges({ kind: 'gpsdo-via', via: 2 }, A, B);
    expect(ch.map((c) => [c.radioId, c.clockIn, c.clockOut])).toEqual([
      [1, '76.8m', 'off'],
      [2, '10m', '76.8m'],
    ]);
  });

  it('not linked needs nothing; settings already right need nothing', () => {
    expect(W.clockChanges({ kind: 'none' }, A, B)).toEqual([]);
    expect(W.clockChanges({ kind: 'hl2', from: 2 }, { ...A, clockIn: '76.8m' }, { ...B, clockOut: '76.8m' })).toEqual([]);
  });

  it('empty settings read as the defaults', () => {
    expect(W.clockOf({ clockIn: '', clockOut: '' })).toEqual({ clockIn: 'crystal', clockOut: 'off' });
    expect(W.clockText({ clockIn: '76.8m', clockOut: '10m' })).toBe('CL1 76.8 MHz in, CL2 10 MHz out');
  });
});

describe('the wiring offered first', () => {
  it('the saved one, when it reads', () => {
    expect(W.preselect(A, B, 'gpsdo')).toEqual({ kind: 'gpsdo' });
    expect(W.preselect(A, B, `hl2:${MAC_B}`)).toEqual({ kind: 'hl2', from: 2 });
    // (unreadable: from the settings)
    expect(W.preselect({ ...A, clockIn: '10m' }, { ...B, clockIn: '10m' }, 'hl2:zz')).toEqual({ kind: 'gpsdo' });
  });

  it('A’s CL2 into B’s CL1, and the other way round', () => {
    expect(W.preselect({ ...A, clockOut: '76.8m' }, { ...B, clockIn: '76.8m' })).toEqual({ kind: 'hl2', from: 1 });
    expect(W.preselect({ ...A, clockIn: '76.8m' }, { ...B, clockOut: '76.8m' })).toEqual({ kind: 'hl2', from: 2 });
  });

  it('a chain: something upstream feeds A’s CL1, A’s CL2 feeds B (.67 → .70): A feeds B, no warning', () => {
    const a67 = { ...A, name: '.67', clockIn: '76.8m', clockOut: '76.8m' }; // (transmits)
    const b70 = { ...B, name: '.70', clockIn: '76.8m', clockOut: 'off' }; // (receive only)
    const w = W.preselect(a67, b70)!;
    expect(w).toEqual({ kind: 'hl2', from: 1 });
    expect(W.clockChanges(w, a67, b70)).toEqual([]);
    expect(W.txWarning(w, a67, b70)).toBeNull();
    // (the same seen from .70: still .67 feeding)
    expect(W.preselect(b70, a67)).toEqual({ kind: 'hl2', from: 1 });
    expect(W.wiringString(w, [a67, b70])).toBe(`hl2:${MAC_A}`);
  });

  it('a direction is never guessed from an input alone', () => {
    expect(W.preselect({ ...A, clockIn: '76.8m' }, B)).toBeNull();
    expect(W.preselect(A, { ...B, clockIn: '76.8m' })).toBeNull();
    expect(W.preselect({ ...A, clockIn: '76.8m', clockOut: '76.8m' }, B)).toBeNull();
  });

  it('both feeding and both fed is ambiguous: nothing offered', () => {
    expect(W.preselect({ ...A, clockIn: '76.8m', clockOut: '76.8m' }, { ...B, clockIn: '76.8m', clockOut: '76.8m' })).toBeNull();
  });

  it('GPSDO cases: into both; into one feeding the other (either one)', () => {
    expect(W.preselect({ ...A, clockIn: '10m' }, { ...B, clockIn: '10m' })).toEqual({ kind: 'gpsdo' });
    expect(W.preselect({ ...A, clockIn: '10m', clockOut: '76.8m' }, { ...B, clockIn: '76.8m' })).toEqual({ kind: 'gpsdo-via', via: 1 });
    expect(W.preselect({ ...A, clockIn: '76.8m' }, { ...B, clockIn: '10m', clockOut: '76.8m' })).toEqual({ kind: 'gpsdo-via', via: 2 });
    // (one on 10 MHz, the other on its crystal: not known)
    expect(W.preselect({ ...A, clockIn: '10m' }, B)).toBeNull();
  });

  it('nothing set: nothing offered (the operator chooses)', () => {
    expect(W.preselect(A, B)).toBeNull();
    expect(W.preselect({ ...A, clockOut: '76.8m' }, B)).toBeNull();
  });
});

describe('the transmitter clocked from a receive-only radio', () => {
  it('warned when the radio that transmits takes its clock from one that only receives', () => {
    expect(W.txWarning({ kind: 'hl2', from: 2 }, A, B)).toEqual({ tx: A, source: B });
    expect(W.txWarning({ kind: 'gpsdo-via', via: 2 }, A, B)).toEqual({ tx: A, source: B });
    expect(W.txWarning({ kind: 'hl2', from: 2 }, B, A)).toEqual({ tx: A, source: B });
  });

  it('not when the transmitter feeds, both share a reference, they aren’t linked, or both (or neither) transmit', () => {
    expect(W.txWarning({ kind: 'hl2', from: 1 }, A, B)).toBeNull();
    expect(W.txWarning({ kind: 'gpsdo-via', via: 1 }, A, B)).toBeNull();
    expect(W.txWarning({ kind: 'gpsdo' }, A, B)).toBeNull();
    expect(W.txWarning({ kind: 'none' }, A, B)).toBeNull();
    const C = radio(3, 3);
    expect(W.txWarning({ kind: 'hl2', from: 3 }, A, C)).toBeNull();
    expect(W.txWarning({ kind: 'hl2', from: 2 }, B, { ...radio(4, 4), capabilities: 0 })).toBeNull();
  });

  it('the other way round is offered for the two that have one', () => {
    expect(W.reversed({ kind: 'hl2', from: 2 }, A, B)).toEqual({ kind: 'hl2', from: 1 });
    expect(W.reversed({ kind: 'gpsdo-via', via: 1 }, A, B)).toEqual({ kind: 'gpsdo-via', via: 2 });
    expect(W.reversed({ kind: 'gpsdo' }, A, B)).toBeNull();
    expect(W.reversed({ kind: 'none' }, A, B)).toBeNull();
  });

  it('titles name the radios', () => {
    expect(W.wiringTitle({ kind: 'hl2', from: 2 }, A, B)).toBe("HL2 2's CL2 into HL2 1's CL1");
    expect(W.wiringTitle({ kind: 'gpsdo-via', via: 1 }, A, B)).toBe("10 MHz into HL2 1, its CL2 into HL2 2's CL1");
  });
});
