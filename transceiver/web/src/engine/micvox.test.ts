import { afterEach, describe, expect, it, vi } from 'vitest';
import { encoded, FLAG_VOX, FLAG_VOX_ONLY, Mic } from './mic';

// VOX through Input NR and the noise gate: the server reads the mic, the page's VOX goes by its reading.

const frame = (v: number) => new Float32Array(960).fill(v);
const pcm = (v: number) => {
  const b = new Uint8Array(1920);
  const dv = new DataView(b.buffer);
  for (let i = 0; i < 960; i++) dv.setInt16(2 * i, Math.round(v * 32767), true);
  return b;
};

/** This browser's microphone, as if captured (PCM: no encoder), its frames as the worklet gives them. */
function captured() {
  const m = new Mic();
  m.codec = 'pcm';
  // (running, without a capture: the frames are fed by hand)
  (m as unknown as { ctx: object }).ctx = { close: async () => undefined };
  const sent: { flags: number; frame: number }[] = [];
  m.onFrame = (_c, _p, flags, n) => void sent.push({ flags, frame: n });
  const vox: { db: number; open: boolean; frame: number }[] = [];
  m.onVox = (db, open, n) => void vox.push({ db, open, frame: n });
  const feed = (k: number, v = 0.1) => {
    for (let i = 0; i < k; i++) (m as unknown as { frame: (x: Float32Array) => void }).frame(frame(v));
  };
  return { m, sent, vox, feed };
}

afterEach(() => vi.restoreAllMocks());

describe('VOX through the server', () => {
  it('both off: the frame’s own level, nothing to the server until sending (as before)', () => {
    const { sent, vox, feed } = captured();
    feed(3, 0.5);
    expect(sent).toEqual([]);
    expect(vox.map((v) => v.frame)).toEqual([1, 2, 3]);
    expect(vox[0]!.db).toBeCloseTo(-3.01, 1); // (a steady 0.5: read as a sine's peak)
    expect(vox.every((v) => v.open)).toBe(true);
  });

  it('on: every frame to the server for VOX only while nothing is sent, VOX keyed by its reading and not the frame', () => {
    const { m, sent, vox, feed } = captured();
    m.serverVox = true;
    feed(3, 0.5);
    expect(vox).toEqual([]); // (the frame's own level, loud as it is, keys nothing)
    expect(sent).toEqual([1, 2, 3].map((n) => ({ flags: FLAG_VOX | FLAG_VOX_ONLY, frame: n })));
    m.voxReading({ frame: 1, levelDbfs: -70, gateOpen: false, gateDbfs: -60 });
    expect(vox).toEqual([{ db: -70, open: false, frame: 1 }]);
    expect(m.voxDb).toBe(-70);
    expect(m.gateReading).toEqual({ level: -60, open: false });
  });

  it('the lead counts from the frame the reading names (the round trip and the chain’s delays behind it)', () => {
    const { m, sent, feed } = captured();
    m.serverVox = true;
    m.leadMs = 100;
    feed(30);
    // The reading of frame 30 says the voice began in frame 28; it comes back as frame 30 is the last here.
    m.voxReading({ frame: 28, levelDbfs: -10, gateOpen: true, gateDbfs: -10 });
    m.trigger(28);
    m.sending = true;
    sent.length = 0;
    feed(1);
    // From 28 − 5 = 23: 23..30 again for the transmitter (no flags), then 31 measured as it goes.
    expect(sent.map((s) => s.flags)).toEqual([0, 0, 0, 0, 0, 0, 0, 0, FLAG_VOX]);
    expect(sent.at(-1)!.frame).toBe(31);
    // Sending: each frame goes measured, for the transmitter too (the hang keeps being fed).
    feed(1);
    expect(sent.at(-1)).toEqual({ flags: FLAG_VOX, frame: 32 });
    // Stopped: back to VOX only.
    m.sending = false;
    feed(1);
    expect(sent.at(-1)).toEqual({ flags: FLAG_VOX | FLAG_VOX_ONLY, frame: 33 });
  });

  it('a trigger is stale 100 ms after it was given, however far back the frame it names', () => {
    const { m, sent, feed } = captured();
    m.serverVox = true;
    m.leadMs = 0;
    feed(30);
    m.trigger(20);
    feed(4);
    m.sending = true;
    sent.length = 0;
    feed(1);
    expect(sent).toHaveLength(16); // (still in force: 20..35)
    m.sending = false;
    m.trigger(30);
    feed(6);
    m.sending = true;
    sent.length = 0;
    feed(1);
    expect(sent).toHaveLength(1); // (stale: from this frame only)
  });

  it('readings stop: VOX’s level and the gate’s meter go blank rather than hold', () => {
    let now = 1000;
    vi.spyOn(performance, 'now').mockImplementation(() => now);
    const { m, feed } = captured();
    m.serverVox = true;
    m.voxReading({ frame: 0, levelDbfs: -20, gateOpen: true, gateDbfs: -25 });
    feed(1);
    expect(m.voxDb).toBe(-20);
    now += 300;
    feed(1);
    expect(m.voxDb).toBe(-120);
    expect(m.gateReading).toBeNull();
  });

  it('a frame number that wrapped is taken as the nearest', () => {
    const { m, vox, feed } = captured();
    m.serverVox = true;
    feed(1);
    // (frame 1 here, its delays taken off by the server: two back, as a 32-bit count)
    m.voxReading({ frame: 2 ** 32 - 1, levelDbfs: -20, gateOpen: true, gateDbfs: -20 });
    expect(vox.at(-1)!.frame).toBe(-1);
  });

  it('the gate’s meter alone: frames read by the server, VOX on the frame’s own level', () => {
    const { m, sent, vox, feed } = captured();
    m.serverGate = true;
    feed(1, 0.5);
    expect(sent).toEqual([{ flags: FLAG_VOX | FLAG_VOX_ONLY, frame: 1 }]);
    expect(vox).toHaveLength(1);
    m.voxReading({ frame: 1, levelDbfs: -90, gateOpen: false, gateDbfs: -50 });
    expect(vox).toHaveLength(1); // (not VOX's)
    expect(m.gateReading).toEqual({ level: -50, open: false });
    m.serverGate = false;
    expect(m.gateReading).toBeNull();
  });

  it('off again, or the mic stopped: nothing more to the server, readings ignored', () => {
    const { m, sent, vox, feed } = captured();
    m.serverVox = true;
    feed(1);
    m.serverVox = false;
    feed(1);
    expect(sent).toHaveLength(1);
    m.serverVox = true;
    m.stop();
    m.voxReading({ frame: 1, levelDbfs: -10, gateOpen: true, gateDbfs: -10 });
    expect(vox).toHaveLength(1); // (the frame's own, while it was off)
  });

  it('the server computer’s microphone: read there (TxHostMic.vox), nothing sent from here, VOX by the reading', async () => {
    const m = new Mic();
    m.codec = 'pcm';
    m.host = 'coreaudio:mic';
    const told: { vox: boolean; sending: boolean; fromFrame: number }[] = [];
    m.onHost = (x) => void told.push(x);
    const sent: unknown[] = [];
    m.onFrame = (...a) => void sent.push(a);
    const vox: number[] = [];
    m.onVox = (_db, _o, n) => void vox.push(n);
    await m.start();
    expect(told.at(-1)!.vox).toBe(false);
    m.serverVox = true;
    expect(told.at(-1)!.vox).toBe(true);
    m.serverGate = true; // (already read: nothing more to say)
    const n = told.length;
    m.serverGate = false;
    expect(told.length).toBe(n);
    m.leadMs = 100;
    for (let k = 100; k < 120; k++) m.hostFrame(0, pcm(0.5), k);
    expect(vox).toEqual([]);
    m.voxReading({ frame: 117, levelDbfs: -10, gateOpen: true, gateDbfs: -10 });
    expect(vox).toEqual([117]);
    m.trigger(117);
    m.sending = true;
    m.hostFrame(0, pcm(0.5), 120);
    expect(told.at(-1)).toMatchObject({ sending: true, fromFrame: 112, vox: true });
    m.serverVox = false;
    expect(told.at(-1)!.vox).toBe(false);
    expect(sent).toEqual([]);
  });
});

describe('an encoded frame’s flags and number', () => {
  it('by its time, those before it dropped; else the oldest; else none', () => {
    const q = [
      { ts: 0, flags: 12, frame: 1 },
      { ts: 20_000, flags: 4, frame: 2 },
      { ts: 40_000, flags: 0, frame: 3 },
    ];
    expect(encoded(q, 20_000)).toEqual({ flags: 4, frame: 2 });
    expect(q).toHaveLength(1);
    expect(encoded(q, 99)).toEqual({ flags: 0, frame: 3 });
    expect(encoded(q, 0)).toEqual({ flags: 0, frame: 0 });
  });
});
