import { describe, expect, it } from 'vitest';
import { Mic } from './mic';

// PCM frames of the server computer's microphone, as 0x23 carries them: 960 samples s16le.
const pcm = (v: number) => {
  const b = new Uint8Array(1920);
  const dv = new DataView(b.buffer);
  for (let i = 0; i < 960; i++) dv.setInt16(2 * i, Math.round(v * 32767), true);
  return b;
};

function hostMic() {
  const m = new Mic();
  m.codec = 'pcm';
  m.host = 'coreaudio:mic';
  const told: { device: string; sending: boolean; fromFrame: number; codec: string; vox: boolean }[] = [];
  m.onHost = (x) => void told.push(x);
  const browser: unknown[] = [];
  m.onFrame = (...a) => void browser.push(a);
  return { m, told, browser };
}

describe('the server computer’s microphone', () => {
  it('on and off by start and stop, no capture here; its frames give the level and VOX', async () => {
    const { m, told, browser } = hostMic();
    await m.start();
    expect(m.running).toBe(true);
    expect(m.onHostDevice).toBe(true);
    expect(told.at(-1)).toEqual({ device: 'coreaudio:mic', sending: false, fromFrame: 0, codec: 'pcm', vox: false });
    const vox: number[] = [];
    m.onVox = (db) => void vox.push(db);
    m.hostFrame(0, pcm(0.5), 7);
    expect(m.level).toBeCloseTo(-6.02, 1);
    expect(vox).toHaveLength(1);
    expect(vox[0]).toBeGreaterThan(-7);
    m.stop();
    expect(m.running).toBe(false);
    expect(told.at(-1)).toMatchObject({ device: '', sending: false });
    // (after stop: its frames are nothing to it)
    m.hostFrame(0, pcm(0.5), 8);
    expect(m.level).toBe(-120);
    expect(browser).toEqual([]);
  });

  it('PTT: the transmitter takes from the next frame on, the server told once; let go: told at once', async () => {
    const { m, told, browser } = hostMic();
    await m.start();
    for (let n = 100; n < 105; n++) m.hostFrame(0, pcm(0.1), n);
    const before = told.length;
    m.sending = true;
    expect(told.length).toBe(before); // (at the next frame, as a captured one would go)
    m.hostFrame(0, pcm(0.1), 105);
    expect(told.at(-1)).toMatchObject({ device: 'coreaudio:mic', sending: true, fromFrame: 105 });
    for (let n = 106; n < 110; n++) m.hostFrame(0, pcm(0.1), n);
    expect(told.length).toBe(before + 1); // (each frame after goes straight from the device: nothing to say)
    m.sending = false;
    expect(told.at(-1)).toMatchObject({ sending: false });
    expect(browser).toEqual([]); // (never by way of the page)
  });

  it('VOX: from its lead before the trigger, as far back as the history goes', async () => {
    const { m, told } = hostMic();
    await m.start();
    m.leadMs = 100;
    for (let n = 0; n < 20; n++) m.hostFrame(0, pcm(0.1), n);
    m.trigger(); // keyed on frame 19
    m.sending = true;
    m.hostFrame(0, pcm(0.1), 20);
    expect(told.at(-1)).toMatchObject({ sending: true, fromFrame: 14 }); // 19 − 100 ms
    m.sending = false;
    // a lead longer than the history kept (1 s): from its oldest
    m.leadMs = 2000;
    for (let n = 21; n < 80; n++) m.hostFrame(0, pcm(0.1), n);
    m.trigger();
    m.sending = true;
    m.hostFrame(0, pcm(0.1), 80);
    expect(told.at(-1)).toMatchObject({ sending: true, fromFrame: 31 });
  });

  it('a new connection: told again, sending starting afresh; the codec as this browser can decode', async () => {
    const { m, told } = hostMic();
    await m.start();
    m.sending = true;
    m.hostFrame(0, pcm(0.1), 3);
    m.resendHost();
    expect(told.at(-1)).toMatchObject({ device: 'coreaudio:mic', sending: false });
    m.hostFrame(0, pcm(0.1), 0); // numbered afresh
    expect(told.at(-1)).toMatchObject({ sending: true, fromFrame: 0 });
    m.setCodec('opus');
    expect(told.at(-1)!.codec).toBe(typeof AudioDecoder === 'undefined' ? 'pcm' : 'opus');
  });
});
