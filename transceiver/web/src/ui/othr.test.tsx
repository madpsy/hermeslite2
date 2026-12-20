// The OTH radar canceller's control: its words for each state the server reports, and the button, quality and
// readout as rendered (what a click sends).

import { describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
  g.document = { baseURI: 'https://hl2trx.local:8443/' };
});

import { renderToStaticMarkup } from 'react-dom/server';
import { create } from '@bufbuild/protobuf';
import { ReceiverStateSchema } from '../wire/gen/control_pb';
import * as O from '../engine/othr';
import { OthrControl } from './Receiver';
import { useStore } from '../store';

const put = (o: Record<string, unknown>) => {
  useStore.setState(o as never);
  Object.assign(useStore.getInitialState(), o);
};

const radar = (o: Partial<O.OthrRadarView> = {}): O.OthrRadarView => ({ rateHz: 40, centreMhz: 7_017_100_000_000n / 1000n, widthHz: 14_700, score: 0.9, lockedS: 12.6, ...o });
const state = (o: Partial<O.OthrView> = {}): O.OthrView => ({ on: true, delayS: 0.614, sliceHz: 96_000, removedDb: 8.3, radars: [radar()], ...o });

describe('the canceller in words', () => {
  it('rates as the readout shows them', () => {
    expect(O.rate(40.00005)).toBe('40/s');
    expect(O.rate(37.3)).toBe('37.3/s');
    expect(O.rate(49.96)).toBe('50/s');
  });

  it('the readout: the rates taken out, a dash while it listens, nothing while off or starting', () => {
    expect(O.readout(false, state())).toBe('');
    expect(O.readout(true, undefined)).toBe('');
    expect(O.readout(true, state({ on: false }))).toBe('');
    expect(O.readout(true, state({ radars: [] }))).toBe('—');
    expect(O.readout(true, state({ radars: [radar(), radar({ rateHz: 50 })] }))).toBe('40/s · 50/s');
  });

  it('a radar: where and how wide when the slice shows it, and for how long', () => {
    expect(O.radarWords(radar())).toBe('40/s, 14.7 kHz wide at 7.017 MHz, held 12 s');
    expect(O.radarWords(radar({ widthHz: 0 }))).toBe('40/s, held 12 s');
  });

  it('the tooltip in every state', () => {
    expect(O.title(false, false, undefined, false)).toMatch(/about 0\.6 s later while it is on \(click to turn on\)$/);
    expect(O.title(false, true, undefined, false)).toMatch(/about 0\.3 s later/);
    expect(O.title(true, false, state(), true)).toMatch(/doesn’t run with diversity/);
    expect(O.title(true, false, undefined, false)).toBe('OTH radar canceller: starting (click to turn off)');
    expect(O.title(true, false, state({ radars: [] }), false)).toBe('OTH radar canceller: on over 96 kHz round the receiver, listening: no radar found (the audio 0.61 s later; click to turn off)');
    expect(O.title(true, false, state(), false)).toBe(
      'OTH radar canceller: taking out a radar: 40/s, 14.7 kHz wide at 7.017 MHz, held 12 s, 8.3 dB taken out (the audio 0.61 s later; click to turn off)',
    );
    expect(O.title(true, false, state({ sliceHz: 0, radars: [radar({ widthHz: 0 }), radar({ rateHz: 50, widthHz: 0 })] }), false)).toMatch(
      /^OTH radar canceller: taking out 2 radars: 40\/s, held 12 s; 50\/s, held 12 s, 8\.3 dB taken out/,
    );
  });
});

describe('the control', () => {
  const rx = (othr?: { on: boolean; fast: boolean }, diversity = false) =>
    create(ReceiverStateSchema, { receiverId: 4, params: { othr, diversity: diversity ? { on: true } : undefined } } as never);

  it('off: the button not pressed, the quality greyed, no readout', () => {
    put({ othr: {} });
    const h = renderToStaticMarkup(<OthrControl r={rx()} update={() => {}} />);
    expect(h).toContain('aria-pressed="false"');
    expect(h).toMatch(/<select[^>]*disabled=""/);
    expect(h).not.toContain('othr-read');
  });

  it('on and taking a radar out: pressed, its rate beside it', () => {
    put({ othr: { 4: state() } });
    const h = renderToStaticMarkup(<OthrControl r={rx({ on: true, fast: false })} update={() => {}} />);
    expect(h).toContain('aria-pressed="true"');
    expect(h).toMatch(/class="btn on "/);
    expect(h).toMatch(/othr-read[^>]*>40\/s</);
    expect(h).toContain('<option value="best" selected="">Best</option>');
  });

  it('on with diversity: a warning, as it doesn’t run', () => {
    put({ othr: {} });
    const h = renderToStaticMarkup(<OthrControl r={rx({ on: true, fast: true }, true)} update={() => {}} />);
    expect(h).toMatch(/class="btn on warn"/);
    expect(h).toContain('<option value="fast" selected="">Fast</option>');
  });

  it('a click sends the switch with the quality kept, and the quality with the switch kept', () => {
    expect(O.toggled(false, true)).toEqual({ othr: { on: true, fast: true } });
    expect(O.toggled(true, false)).toEqual({ othr: { on: false, fast: false } });
    expect(O.withQuality(true, 'fast')).toEqual({ othr: { on: true, fast: true } });
    expect(O.withQuality(false, 'best')).toEqual({ othr: { on: false, fast: false } });
  });
});
