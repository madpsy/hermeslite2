// The FT window's transmit part with Hound on: only what a hound may do is there to press.

import { describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>([['hl2trx.station', JSON.stringify({ call: 'W9XYZ', locator: 'EN37ab' })]]);
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: () => true });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
});
// (rendered off a browser: a store's snapshot is what it holds now)
vi.mock('react', async (real) => ({ ...(await real<object>()), useSyncExternalStore: (_s: unknown, get: () => unknown) => get() }));
vi.mock('../engine/datatx', async (real) => ({ ...(await real<object>()), ready: () => true, onChange: () => () => {} }));
import { renderToStaticMarkup } from 'react-dom/server';
import * as F from '../engine/ftqso';
import { SfoxDecoder, type FoxState } from '../engine/decoders/sfox';
import { FtTx } from './FtTx';

const env = { dialHz: () => 14_095_000, source: () => 'FT8 on A' };
/** The buttons, by their text: whether each can be pressed. */
const buttons = (html: string) => Object.fromEntries([...html.matchAll(/<button([^>]*)>([^<]*)<\/button>/g)].map((m) => [m[2]!.trim(), !/ disabled=""/.test(m[1]!)]));

describe('Hound in the FT window', () => {
  it('Tx1 and Tx3 only, no CQ, Rx all offered; FT4 has none of it', () => {
    const q = F.of(1, 'ft8', env);
    let html = renderToStaticMarkup(<FtTx q={q} />);
    expect(buttons(html)).toMatchObject({ Hound: true, CQ: true, 'Tx 2': true, 'Tx 6': true });
    expect(html).not.toContain('Rx all');
    q.act((s) => s.setSpecOp('HOUND'));
    html = renderToStaticMarkup(<FtTx q={q} />);
    expect(buttons(html)).toMatchObject({ Hound: true, CQ: false, 'Tx 1': true, 'Tx 2': false, 'Tx 3': true, 'Tx 4': false, 'Tx 5': false, 'Tx 6': false });
    expect(html).toContain('Rx all');
    expect(html).toContain('Hound: double-click the Fox to call it');
    q.setMode('ft4');
    expect(buttons(renderToStaticMarkup(<FtTx q={q} />))).not.toHaveProperty('Hound');
    F.drop(1);
  });

  it('says which SuperFox is heard, for a minute, only with Hound on', async () => {
    const { q, fox } = await withSuperFox();
    const html = () => renderToStaticMarkup(<FtTx q={q} />);
    expect(html()).not.toContain('SuperFox KH7Z');
    fox.last = { periodMs: Date.now() - 20_000, fox: 'KH7Z', snr: -7 };
    expect(html()).toMatch(/SuperFox KH7Z, -7 dB/);
    fox.last.periodMs -= 60_000;
    expect(html()).not.toContain('SuperFox KH7Z');
    fox.last.periodMs += 60_000;
    q.act((s) => s.setSpecOp('NONE'));
    expect(html()).not.toContain('SuperFox KH7Z');
    F.drop(1);
  });
});

/** A hound whose SuperFox decoder says what's put in `fox`. */
async function withSuperFox() {
  const q = F.of(1, 'ft8', env);
  q.act((s) => s.setSpecOp('HOUND'));
  const fox: FoxState = { error: '', decodes: [], last: null };
  q.fox = Object.assign(new SfoxDecoder(1, { dialHz: () => 0, calls: () => [], heard: () => {}, changed: () => {} }), { get: () => fox });
  return { q, fox };
}
