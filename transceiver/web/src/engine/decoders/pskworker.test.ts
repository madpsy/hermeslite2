// The PSK worker with its real WebAssembly (public/psk/psk.wasm, made by `npm run build-psk`; without it, skipped):
// audio made here in, text out.

// @ts-expect-error (node's own: the page's tsconfig has no types for it)
import { existsSync, readFileSync } from 'node:fs';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import type { FromPsk } from './pskpool';
import { PSK_DEFAULT, type PskOpts } from './spec';

const WASM = new URL('../../../public/psk/psk.wasm', import.meta.url);

/** Varicode for what's sent here. */
const V: Record<string, string> = {
  ' ': '1', C: '10101101', Q: '111011101', d: '101101', e: '11', M: '10111011', '0': '10110111', A: '1111101', B: '11101011', K: '101111101', '1': '10111101', k: '10111111', '\n': '11101',
};
/** `text` as PSK31, 12 kHz, at `hz`: idle, the text, the tail. */
function psk31(text: string, hz: number, idle = 48): Float32Array {
  const bits = '0'.repeat(idle) + [...text].map((c) => `${V[c]!}00`).join('') + '1'.repeat(40);
  const x = new Float32Array((bits.length + 1) * 384);
  let was = 1;
  for (let i = 0; i < bits.length; i++) {
    const is = bits[i] === '0' ? -was : was;
    for (let n = 0; n < 384; n++) {
      const t = i * 384 + n;
      const w = (1 - Math.cos((Math.PI * n) / 384)) / 2;
      x[t] = 0.2 * (was * (1 - w) + is * w) * Math.cos((2 * Math.PI * hz * t) / 12000);
    }
    was = is;
  }
  return x;
}
const mix = (...a: Float32Array[]) => Float32Array.from({ length: Math.max(...a.map((x) => x.length)) }, (_, i) => a.reduce((s, x) => s + (x[i] ?? 0), 0));

describe.skipIf(!existsSync(WASM))('the PSK worker', () => {
  const said: FromPsk[] = [];
  let to: (data: unknown) => void;
  beforeAll(async () => {
    let ready: () => void;
    const up = new Promise<void>((r) => (ready = r));
    vi.stubGlobal('self', {
      addEventListener: (_: string, f: (e: { data: unknown }) => void) => (to = (data) => f({ data })),
      postMessage: (m: FromPsk | { type: 'ready' }) => (m.type === 'ready' ? ready() : said.push(m)),
    });
    vi.stubGlobal('fetch', async () => new Response(readFileSync(WASM)));
    await import('./pskworker');
    // (before it's up: nothing, no harm)
    to({ type: 'audio', key: 'a', gen: 0, x: new Float32Array(10) });
    to({ type: 'init', base: '/psk/' });
    await up;
  });
  const opts = (o: Partial<PskOpts> = {}): PskOpts => ({ ...PSK_DEFAULT, ...o });
  const play = (key: string, x: Float32Array, dial = 0) => {
    for (let i = 0; i < x.length; i += 1200) to({ type: 'audio', key, gen: dial, x: x.slice(i, i + 1200) });
  };
  const text = (key: string, gen: number) => said.map((m) => (m.type === 'text' && m.key === key && m.gen === gen ? m.text : '')).join('');
  const bands = (key: string) => said.filter((m) => m.type === 'band' && m.key === key) as Extract<FromPsk, { type: 'band' }>[];

  it('reads what it’s set to, and lists every signal with its text; one picked goes on', () => {
    const a = psk31('CQ CQ de M0ABC M0ABC k\n', 1000);
    const b = psk31('K1ABC de M0A M0A k\n', 1700, 80);
    const x = mix(a, b);
    // (picked at any moment: between two tellings of the band, too)
    for (let i = 0; i < 8; i++) {
      const key = `a${i}`;
      const own = (id: number, is: boolean) => bands(key).flatMap((m) => m.said).filter((s) => (s.id === id) === is).map((s) => s.text).join('');
      to({ type: 'open', key, rate: 12000, opts: opts({ hz: 1000 }) });
      const at = Math.floor(x.length * 0.7) + i * 1300;
      play(key, x.slice(0, at));
      const heard = bands(key).at(-1)!.heard;
      expect(heard.map((h) => [Math.round(h.hz), h.mode]).sort()).toEqual([[1000, 'psk31'], [1700, 'psk31']]);
      const id = heard.find((h) => h.hz > 1500)!.id;
      to({ type: 'set', key, opts: opts({ hz: 1700 }), gen: 1, seconds: 0, pick: id });
      const before = own(id, true);
      play(key, x.slice(at));
      // (not a character lost, nor one twice, where it changed over)
      expect(before + text(key, 1)).toBe('K1ABC de M0A M0A k\n');
      expect('CQ CQ de M0ABC M0ABC k\n'.startsWith(text(key, 0))).toBe(true);
      expect(text(key, 0)).toContain('CQ de M0ABC');
      expect(own(id, false)).toBe('CQ CQ de M0ABC M0ABC k\n');
    }
  });

  it('a retune reads what was there already; another dial forgets it all', () => {
    to({ type: 'open', key: 'b', rate: 12000, opts: opts({ hz: 2500 }) });
    play('b', psk31('CQ de M0ABC k\n', 900));
    expect(text('b', 0)).toBe('');
    to({ type: 'find', key: 'b', near: 910, range: 45, req: 7 });
    expect(said.at(-1)).toMatchObject({ type: 'found', key: 'b', req: 7 });
    to({ type: 'set', key: 'b', opts: opts({ hz: 900 }), gen: 1, seconds: 20 });
    expect(text('b', 1)).toContain('de M0ABC k');
    play('b', new Float32Array(6000), 2);
    expect(bands('b').at(-1)).toMatchObject({ dial: 2, heard: [] });
  });

  it('what makes no sense does nothing', () => {
    const n = said.length;
    to({ type: 'set', key: 'nobody', opts: opts(), gen: 1, seconds: 1 });
    to({ type: 'audio', key: 'nobody', gen: 0, x: new Float32Array(100) });
    to({ type: 'audio', key: 'a0', gen: 0, x: new Float32Array(0) });
    to({ type: 'drop', key: 'nobody' });
    expect(said).toHaveLength(n);
    to({ type: 'find', key: 'nobody', near: 1000, range: 45, req: 1 });
    expect(said.at(-1)).toMatchObject({ type: 'found', hz: NaN, mode: null });
    // (samples that aren't numbers: it goes on reading after them)
    to({ type: 'open', key: 'c', rate: 12000, opts: opts({ hz: 1000 }) });
    play('c', new Float32Array(2400).fill(NaN));
    play('c', psk31('CQ de M0ABC k\n', 1000));
    expect(text('c', 0)).toContain('de M0ABC k');
    to({ type: 'drop', key: 'c' });
    to({ type: 'audio', key: 'c', gen: 0, x: new Float32Array(6000) });
  });
});
