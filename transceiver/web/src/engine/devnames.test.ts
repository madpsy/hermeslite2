import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type State = 'granted' | 'prompt' | 'denied';
/** A browser: the devices' names hidden until the microphone is allowed; `answer` is what the user says. */
const browser = (state: State, answer: 'yes' | 'no' = 'yes', remembers = true) => {
  const b = { state, live: 0, asks: 0, changed: null as null | (() => void), perm: { state, onchange: null as null | (() => void) } };
  const named = () => b.state === 'granted' && (remembers || b.asks > 0);
  const md = {
    addEventListener: (_: string, f: () => void) => (b.changed = f),
    enumerateDevices: async () =>
      named()
        ? [
            { kind: 'audioinput', deviceId: 'a', label: 'Mic A' },
            { kind: 'audiooutput', deviceId: 'b', label: 'Speakers' },
          ]
        : [{ kind: 'audioinput', deviceId: '', label: '' }],
    getUserMedia: async () => {
      b.asks++;
      if (answer === 'no') throw new DOMException('no', 'NotAllowedError');
      b.state = 'granted';
      b.live++;
      return { getTracks: () => [{ stop: () => b.live-- }] };
    },
  };
  vi.stubGlobal('navigator', { mediaDevices: md, permissions: { query: async () => Object.assign(b.perm, { state: b.state }) } });
  return b;
};

let D: typeof import('./devices');
beforeEach(async () => {
  vi.resetModules();
  D = await import('./devices');
});
afterEach(() => vi.unstubAllGlobals());

describe('the devices’ names, without being asked for by hand', () => {
  it('asks once, lets the microphone go, and the lists shown are read again', async () => {
    const b = browser('prompt');
    const told = vi.fn();
    D.follow(told);
    await D.ensureNames();
    expect([b.asks, b.live, told.mock.calls.length]).toEqual([1, 0, 1]);
    const l = await D.list();
    expect([l.named, l.inputs[0]!.label, l.outputs[0]!.label]).toEqual([true, 'Mic A', 'Speakers']);
    await D.ensureNames();
    expect(b.asks).toBe(1);
  });

  it('known already: no question, no microphone opened', async () => {
    const b = browser('granted');
    await D.ensureNames();
    expect(b.asks).toBe(0);
  });

  it('allowed, but told only while a page has used it (Firefox): opened and let go', async () => {
    const b = browser('granted', 'yes', false);
    await D.ensureNames();
    expect([b.asks, b.live, (await D.list()).named]).toEqual([1, 0, true]);
  });

  it('a no stands: not asked where it was refused before, nor again after a refusal', async () => {
    let b = browser('denied');
    await D.ensureNames();
    expect(b.asks).toBe(0);
    vi.resetModules();
    D = await import('./devices');
    b = browser('prompt', 'no');
    await D.ensureNames();
    await D.ensureNames();
    expect(b.asks).toBe(1);
    await expect(D.askNames()).rejects.toThrow('no'); // (by hand, it says why)
  });

  it('the lists follow devices coming and going and the permission, until no longer shown', async () => {
    const b = browser('prompt');
    const told = vi.fn();
    const stop = D.follow(told);
    await new Promise((r) => setTimeout(r, 0));
    b.changed!();
    b.perm.onchange!();
    expect(told).toHaveBeenCalledTimes(2);
    stop();
    b.changed!();
    expect(told).toHaveBeenCalledTimes(2);
  });

  it('a page that may have no microphone (http from another computer) is left in peace', async () => {
    vi.stubGlobal('navigator', {});
    const stop = D.follow(() => undefined);
    await D.ensureNames();
    stop();
  });
});
