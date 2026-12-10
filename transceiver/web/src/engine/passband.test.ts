import { describe, expect, it } from 'vitest';
import { dragEdge } from './passband';
import { Mode } from '../wire/gen/control_pb';

describe('dragging a filter edge', () => {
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
