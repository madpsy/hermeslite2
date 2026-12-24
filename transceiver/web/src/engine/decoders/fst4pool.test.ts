import { describe, expect, it } from 'vitest';
import { Behind, Fst4Runner } from './fst4pool';
import type { Fst4Ask } from './fst4wasm';

/** A worker that keeps what it's asked, and says what it's told to. */
class Fake extends EventTarget {
  got: { type: string; saved?: string; ask?: Fst4Ask }[] = [];
  ended = false;
  postMessage(m: Fake['got'][0]) {
    this.got.push(m);
  }
  terminate() {
    this.ended = true;
  }
  say(data: object) {
    this.dispatchEvent(new MessageEvent('message', { data }));
  }
}

function make() {
  const ws: Fake[] = [];
  const told: (string | null)[] = [];
  const r = new Fst4Runner(
    (e) => told.push(e),
    () => (ws.push(new Fake()), ws.at(-1) as unknown as Worker),
    () => 'http://x/fst4/',
  );
  return { ws, told, r };
}
const ask = (period: number): Fst4Ask => ({ kind: 'fst4w', period, depth: 3, rx: 1500, tol: 100, mine: '' });
const x = () => new Float32Array(4);
const out = (saved: string) => ({ type: 'result', decodes: [], ms: 5, saved });

describe('a decoder’s worker', () => {
  it('is one for them all, one period at a time; the newest waits, one overtaken is Behind', async () => {
    const { ws, told, r } = make();
    ws[0]!.say({ type: 'ready' });
    expect(told).toEqual([null]);
    const a = r.decode(ask(120), x());
    const b = r.decode(ask(120), x());
    const c = r.decode(ask(120), x());
    await expect(b).rejects.toBeInstanceOf(Behind);
    expect(ws[0]!.got.map((m) => m.type)).toEqual(['init', 'decode']);
    ws[0]!.say(out('h1'));
    expect(await a).toEqual({ decodes: [], ms: 5 });
    expect(ws[0]!.got).toHaveLength(3);
    ws[0]!.say(out('h2'));
    await c;
    expect([ws.length, ws[0]!.ended]).toEqual([1, false]);
  });

  it('for a long period ends with it, and the next is told what it had heard', async () => {
    const { ws, r } = make();
    const a = r.decode(ask(900), x());
    ws[0]!.say(out('call K1ABC FN42'));
    await a;
    expect(ws[0]!.ended).toBe(true);
    void r.decode(ask(900), x());
    expect(ws).toHaveLength(2);
    expect(ws[1]!.got[0]).toMatchObject({ type: 'init', saved: 'call K1ABC FN42' });
  });

  it('that fails is replaced, with what was heard before', async () => {
    const { ws, told, r } = make();
    const a = r.decode(ask(120), x());
    ws[0]!.say(out('h'));
    await a;
    const b = r.decode(ask(120), x());
    ws[0]!.say({ type: 'failed', message: 'memory' });
    await expect(b).rejects.toThrow('memory');
    const c = r.decode(ask(120), x());
    expect(ws[1]!.got[0]).toMatchObject({ saved: 'h' });
    ws[1]!.say({ type: 'error', message: 'no file' });
    await expect(c).rejects.toThrow('no file');
    expect(told).toEqual(['no file']);
  });

  it('is ended with the decoder; nothing after', () => {
    const { ws, r } = make();
    void r.decode(ask(120), x());
    r.stop();
    expect(ws[0]!.ended).toBe(true);
    void r.decode(ask(120), x());
    expect(ws).toHaveLength(1);
  });
});
