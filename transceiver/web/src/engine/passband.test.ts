import { describe, expect, it } from 'vitest';
import { applied, dragEdge } from './passband';
import { Mode } from '../wire/gen/control_pb';

describe('dragging a filter edge', () => {
  it('RADE: on its sideband, up to 4 kHz from the carrier', () => {
    expect(dragEdge(Mode.RADE, 100, 3000, 'hi', 5000)).toEqual([100, 4000]);
    expect(dragEdge(Mode.RADE, 100, 3000, 'lo', 600)).toEqual([600, 3000]);
    // (on the lower sideband, below 10 MHz)
    expect(dragEdge(Mode.RADE, -3000, -100, 'lo', -5000)).toEqual([-4000, -100]);
    expect(dragEdge(Mode.RADE, -3000, -100, 'hi', -600)).toEqual([-3000, -600]);
    expect(dragEdge(Mode.RADE, -3000, -100, 'hi', 400)).toEqual([-3000, 0]);
  });

  it('CW, AM, SAM and FM: centred, either edge sets the width', () => {
    expect(dragEdge(Mode.CWU, -250, 250, 'hi', 400)).toEqual([-400, 400]);
    expect(dragEdge(Mode.CWL, -250, 250, 'lo', -150)).toEqual([-150, 150]);
    // (dragged across the carrier: the width it shows, still centred)
    expect(dragEdge(Mode.CWU, -250, 250, 'lo', 100)).toEqual([-100, 100]);
    expect(dragEdge(Mode.CWU, -250, 250, 'hi', 3)).toEqual([-25, 25]);
    expect(dragEdge(Mode.CWU, -250, 250, 'hi', 9000)).toEqual([-1500, 1500]);
    expect(dragEdge(Mode.AM, -5000, 5000, 'lo', -6123)).toEqual([-6125, 6125]);
    expect(dragEdge(Mode.SAM, -5000, 5000, 'hi', 100)).toEqual([-1000, 1000]);
    expect(dragEdge(Mode.FM, -6000, 6000, 'hi', 50000)).toEqual([-16000, 16000]);
  });

  it('USB above the carrier, LSB below: an edge never crosses it or the other', () => {
    expect(dragEdge(Mode.USB, 100, 2800, 'hi', 3014)).toEqual([100, 3010]);
    expect(dragEdge(Mode.USB, 100, 2800, 'lo', -400)).toEqual([0, 2800]);
    expect(dragEdge(Mode.USB, 100, 2800, 'lo', 2790)).toEqual([2750, 2800]);
    expect(dragEdge(Mode.USB, 100, 2800, 'hi', 20000)).toEqual([100, 10000]);
    expect(dragEdge(Mode.LSB, -2800, -100, 'hi', 300)).toEqual([-2800, 0]);
    expect(dragEdge(Mode.LSB, -2800, -100, 'lo', -3500)).toEqual([-3500, -100]);
    expect(dragEdge(Mode.LSB, -2800, -100, 'lo', -50)).toEqual([-150, -100]);
  });

  it('other modes: free, the edges kept apart', () => {
    expect(dragEdge(Mode.IQ, -5000, 5000, 'lo', 4990)).toEqual([4950, 5000]);
  });
});

describe('the passband heard', () => {
  it("the adaptive filter's in SSB while it runs, else the operator's", () => {
    const usb = { params: { mode: Mode.USB, lowHz: 100, highHz: 2900 } };
    expect(applied(usb)).toEqual([100, 2900]);
    expect(applied(usb, { lowHz: 0, highHz: 3750 })).toEqual([0, 3750]);
    expect(applied({ params: { mode: Mode.LSB, lowHz: -2900, highHz: -100 } }, { lowHz: -3600, highHz: -50 })).toEqual([-3600, -50]);
    expect(applied({ params: { mode: Mode.AM, lowHz: -4000, highHz: 4000 } }, { lowHz: 0, highHz: 3750 })).toEqual([-4000, 4000]);
    expect(applied({})).toEqual([0, 0]);
  });
});
