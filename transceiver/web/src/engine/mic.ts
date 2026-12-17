// The microphone: 48 kHz mono, with the browser's echo cancellation, noise suppression and AGC off (the server's
// chain does the processing). 20 ms frames, as Opus (WebCodecs) or PCM s16le.
//
// Or the server computer's own device (`host`): no capture here. The server sends its frames (numbered), and each
// goes through what a captured one does (the level, the spectrum, VOX, the gate's detector, the history for VOX's
// lead); where a captured frame would be sent, the server is told instead to give the transmitter the device's
// frames from that one on (VOX's lead's first), which it does straight from the device, and to stop as soon as
// sending stops.
//
// VOX hears the microphone as the transmitter would send it: through Input NR and the noise gate, which are in the
// server's chain (so the noise they take out doesn't key it). With either on (`serverVox`) each frame goes to the
// server for VOX as well, flagged for VOX only while nothing is being sent, and VOX goes by the server's reading of
// it (`voxReading`, the frame's number with it, so the lead counts from the frame the voice began in); the server
// computer's own microphone is read there without going anywhere. With both off the frame's own level here is the
// same thing, and nothing goes to the server until sending starts.

import { AudioSpectrum } from './fft';
import { voxLevel } from './vox';

/** Frames of history kept for VOX's lead (1 s: its longest, 300 ms, and the time the server's reading of a frame
 * takes to come back, with Input NR's and the gate's delays). */
const HISTORY = 50;

/** A mic frame's flags (its header's byte 7): VOX wants it measured; for VOX only, not for the transmitter. */
export const FLAG_VOX = 4;
export const FLAG_VOX_ONLY = 8;

/** The server's VOX reading of one frame (TxVox). */
export interface VoxReading {
  /** The frame the audio measured began in. */
  frame: number;
  /** The loudest 5 ms after Input NR and the gate, dBFS, before the mic gain. */
  levelDbfs: number;
  gateOpen: boolean;
  /** The gate's detector, dBFS (after the mic gain). */
  gateDbfs: number;
}

/** A server reading older than this is none (the connection's gone, or the server stopped answering), ms. */
const READING_MS = 250;

const WORKLET = `
class MicTap extends AudioWorkletProcessor {
  constructor() { super(); this.buf = new Float32Array(960); this.n = 0; }
  process(inputs) {
    const x = inputs[0] && inputs[0][0];
    if (x) {
      for (let i = 0; i < x.length; i++) {
        this.buf[this.n++] = x[i];
        if (this.n === 960) { this.port.postMessage(this.buf); this.buf = new Float32Array(960); this.n = 0; }
      }
    }
    return true;
  }
}
registerProcessor('hl2trx-mic', MicTap);
`;

export type MicCodec = 'opus' | 'pcm';

/** A node taking audio in `ctx` (48 kHz) to 20 ms frames (960 samples, mixed to mono): `onFrame` gets each. */
export async function frameTap(ctx: AudioContext, onFrame: (x: Float32Array) => void): Promise<AudioWorkletNode> {
  const url = URL.createObjectURL(new Blob([WORKLET], { type: 'application/javascript' }));
  try {
    await ctx.audioWorklet.addModule(url);
  } finally {
    URL.revokeObjectURL(url);
  }
  const node = new AudioWorkletNode(ctx, 'hl2trx-mic', { numberOfInputs: 1, numberOfOutputs: 0, channelCount: 1, channelCountMode: 'explicit' });
  node.port.onmessage = (e) => onFrame(e.data as Float32Array);
  return node;
}

/** The context running. A page just loaded may not start one before it's been used (the browser's rule for audio):
 * then it starts with the first click or key. */
export async function resumed(ctx: Pick<AudioContext, 'state' | 'resume'>, on: Pick<Window, 'addEventListener' | 'removeEventListener'> = window): Promise<void> {
  if (ctx.state === 'running') return;
  const again = () => void ctx.resume().catch(() => undefined);
  const evs = ['pointerdown', 'pointerup', 'keydown'] as const;
  for (const e of evs) on.addEventListener(e, again, true);
  try {
    await ctx.resume();
  } finally {
    for (const e of evs) on.removeEventListener(e, again, true);
  }
}

/** A microphone that couldn't be opened with the page for a reason that's no fault: not allowed, none there, or a
 * page that may not have one. (Asked for by hand, it's said.) */
export const micDeclined = (e: unknown): boolean => ['NotAllowedError', 'NotFoundError', 'SecurityError'].includes((e as Error)?.name);

export class Mic {
  private ctx: AudioContext | null = null;
  private stream: MediaStream | null = null;
  private node: AudioWorkletNode | null = null;
  private enc: AudioEncoder | null = null;
  private ts = 0;
  /** Peak of the last frame, dBFS (before the server's gain). */
  level = -120;
  /** The mic's spectrum, before any processing (for the TX EQ's display). */
  readonly spectrum = new AudioSpectrum(4096, 48000);
  /** Frames go out only while this is set. */
  get sending(): boolean {
    return this.isSending;
  }
  set sending(v: boolean) {
    this.isSending = v;
    // (the server computer's microphone: stopped at once, not at the next frame)
    if (!v && this.hostSending) {
      this.hostSending = false;
      this.tellHost();
    }
  }
  private isSending = false;
  /** The server computer's device to take ('': this browser's microphone); set before start(). */
  host = '';
  /** What the server is told about its microphone: the device ('' none), whether its frames go to the transmitter,
   * from which one, and the codec of those it sends here. */
  onHost: (m: { device: string; sending: boolean; fromFrame: number; codec: MicCodec; vox: boolean }) => void = () => {};
  private hostOn = false;
  private hostSending = false;
  private hostFrom = 0;
  private hostDec: AudioDecoder | null = null;
  /** VOX: each frame's level (the loudest 5 ms, dBFS), whether the noise gate was open for any of it, and the
   * frame's number. Without `serverVox`, the frame's own, before `sending` is looked at so VOX can set it; with it,
   * the server's reading as it comes back. */
  onVox: (db: number, gateOpen: boolean, frame: number) => void = () => {};
  /** VOX goes by the server's reading of each frame (Input NR or the noise gate on). */
  get serverVox(): boolean {
    return this.isServerVox;
  }
  set serverVox(v: boolean) {
    if (v === this.isServerVox) return;
    const was = this.measured;
    this.isServerVox = v;
    if (this.hostOn && was !== this.measured) this.tellHost();
  }
  private isServerVox = false;
  /** The server reads each frame for the noise gate's meter alone (its settings being set: `gateReading`), VOX going
   * by the frame's own level unless `serverVox`. */
  get serverGate(): boolean {
    return this.isServerGate;
  }
  set serverGate(v: boolean) {
    if (v === this.isServerGate) return;
    const was = this.measured;
    this.isServerGate = v;
    if (this.hostOn && was !== this.measured) this.tellHost();
  }
  private isServerGate = false;
  /** Each frame read by the server (for VOX, or the gate's meter). */
  private get measured(): boolean {
    return this.isServerVox || this.isServerGate;
  }
  /** When the server's last reading came (performance.now()). */
  private voxAt = -Infinity;
  /** The gate as the server's last reading had it. */
  private gateDb = -120;
  private gateWas = true;
  /** The last frame's VOX level. */
  voxDb = -120;
  /** When sending starts after `trigger()`: this much of the audio from before the trigger goes first, ms. */
  leadMs = 0;
  private history: Float32Array[] = [];
  private frameNo = 0;
  private triggerAt: number | null = null;
  /** The frame trigger() was called on (the one it names may be earlier). */
  private triggeredOn = 0;
  private wasSending = false;
  /** A frame to the server: its codec and payload, flags (FLAG_VOX...) and number. */
  onFrame: (codec: number, payload: Uint8Array, flags: number, frame: number) => void = () => {};
  /** What each frame being encoded is (by its time): its flags and number. */
  private encoding: { ts: number; flags: number; frame: number }[] = [];
  codec: MicCodec = 'opus';
  /** Every captured frame, raw (the voice keyer's recorder). */
  onCapture: ((x: Float32Array) => void) | null = null;
  /** The voice keyer's frames: their own encoder, so the live mic's never mixes in. */
  private injEnc: AudioEncoder | null = null;
  private injTs = 0;

  /** The microphone's own stream (a recording takes the operator's side from it). */
  get mediaStream(): MediaStream | null {
    return this.stream;
  }

  get running(): boolean {
    return this.ctx !== null || this.hostOn;
  }

  /** On the server computer's device. */
  get onHostDevice(): boolean {
    return this.hostOn;
  }

  /** The microphone went (unplugged, taken by the system, the capture interrupted), and whether it was sending. */
  onEnded: ((wasSending: boolean) => void) | null = null;
  private starting: Promise<void> | null = null;
  /** Bumped by stop(): a start still on its way sees it and undoes itself. */
  private gen = 0;

  /** Starts the capture (once: a second call while one is on its way waits for it). */
  start(deviceId?: string): Promise<void> {
    if (this.ctx || this.hostOn) return Promise.resolve();
    if (this.host) {
      this.hostOn = true;
      this.hostSending = false;
      this.tellHost();
      return Promise.resolve();
    }
    if (!this.starting) this.starting = this.open(deviceId).finally(() => (this.starting = null));
    return this.starting;
  }

  private async open(deviceId?: string): Promise<void> {
    const gen = this.gen;
    let stream: MediaStream | null = null;
    let ctx: AudioContext | null = null;
    try {
      if (!navigator.mediaDevices) throw new DOMException('the browser allows it only on a secure page (https, or on the server’s own computer)', 'SecurityError');
      stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          deviceId: deviceId ? { exact: deviceId } : undefined,
          echoCancellation: false,
          noiseSuppression: false,
          autoGainControl: false,
          channelCount: 1,
          sampleRate: 48_000,
        },
      });
      ctx = new AudioContext({ sampleRate: 48_000, latencyHint: 'interactive' });
      const url = URL.createObjectURL(new Blob([WORKLET], { type: 'application/javascript' }));
      try {
        await ctx.audioWorklet.addModule(url);
      } finally {
        URL.revokeObjectURL(url);
      }
      const src = ctx.createMediaStreamSource(stream);
      const node = new AudioWorkletNode(ctx, 'hl2trx-mic', { numberOfInputs: 1, numberOfOutputs: 0, channelCount: 1 });
      node.port.onmessage = (e) => this.frame(e.data as Float32Array);
      src.connect(node);
      await resumed(ctx);
      if (gen !== this.gen) throw new Error('stopped');
      this.stream = stream;
      this.ctx = ctx;
      this.node = node;
      const ended = () => {
        if (this.ctx !== ctx) return;
        const was = this.sending;
        this.stop();
        this.onEnded?.(was);
      };
      for (const t of stream.getTracks()) t.onended = ended;
      ctx.onstatechange = () => {
        if (ctx!.state === 'closed') ended();
      };
      this.setupEncoder();
    } catch (e) {
      stream?.getTracks().forEach((t) => t.stop());
      void ctx?.close().catch(() => undefined);
      if (gen !== this.gen) return;
      throw e;
    }
  }

  private setupEncoder(): void {
    this.enc?.close();
    this.enc = null;
    this.encoding = [];
    if (this.codec !== 'opus' || typeof AudioEncoder === 'undefined') return;
    try {
      const enc = new AudioEncoder({
        output: (chunk) => {
          const b = new Uint8Array(chunk.byteLength);
          chunk.copyTo(b);
          const m = encoded(this.encoding, chunk.timestamp);
          // (one for VOX only goes whatever `sending` says: the server measures it and sends nothing)
          if (this.sending || m.flags & FLAG_VOX_ONLY) this.onFrame(1, b, m.flags, m.frame);
        },
        error: () => {
          this.enc = null;
        },
      });
      // High quality: 128 kb/s, 20 ms frames, full band.
      enc.configure({
        codec: 'opus',
        sampleRate: 48_000,
        numberOfChannels: 1,
        bitrate: 128_000,
        opus: { frameDuration: 20_000, complexity: 10, signal: 'voice' } as never,
      } as AudioEncoderConfig);
      this.enc = enc;
    } catch {
      this.enc = null;
    }
  }

  setCodec(c: MicCodec): void {
    this.codec = c;
    if (this.ctx) this.setupEncoder();
    if (this.hostOn) {
      this.hostDec?.close();
      this.hostDec = null;
      this.tellHost();
    }
  }

  /** The codec the server sends its microphone's frames in: Opus where this browser can decode it. */
  private hostCodec(): MicCodec {
    return this.codec === 'opus' && typeof AudioDecoder !== 'undefined' ? 'opus' : 'pcm';
  }

  /** The server told again what its microphone is to do (sent again after a reconnection: `resendHost`). */
  private tellHost(): void {
    this.onHost({ device: this.hostOn ? this.host : '', sending: this.hostOn && this.hostSending, fromFrame: this.hostFrom, codec: this.hostCodec(), vox: this.hostOn && this.measured });
  }

  /** A new connection to the server: it's told again (it knows nothing of the last). */
  resendHost(): void {
    if (this.hostOn) {
      // (frames numbered afresh may follow: sending starts again from the next one)
      this.hostSending = false;
      this.tellHost();
    }
  }

  /** A frame of the server computer's microphone (0x23): codec (0 PCM, 1 Opus), payload, its number. */
  hostFrame(codec: number, payload: Uint8Array, n: number): void {
    if (!this.hostOn) return;
    if (codec === 0) {
      const dv = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
      const x = new Float32Array(payload.byteLength >> 1);
      for (let i = 0; i < x.length; i++) x[i] = dv.getInt16(2 * i, true) / 32768;
      this.frame(x, n);
      return;
    }
    if (typeof AudioDecoder === 'undefined') return;
    if (!this.hostDec || this.hostDec.state === 'closed') {
      try {
        const d = new AudioDecoder({
          output: (a) => {
            const x = new Float32Array(a.numberOfFrames);
            a.copyTo(x, { planeIndex: 0, format: 'f32-planar' });
            const no = Math.round(a.timestamp / 20_000);
            a.close();
            this.frame(x, no);
          },
          error: () => {
            this.hostDec = null;
          },
        });
        d.configure({ codec: 'opus', sampleRate: 48_000, numberOfChannels: 1 });
        this.hostDec = d;
      } catch {
        return;
      }
    }
    // (the frame's number carried as its time: the decoded frame keeps it)
    this.hostDec.decode(new EncodedAudioChunk({ type: 'key', timestamp: n * 20_000, data: payload }));
  }

  /** VOX has just keyed, on frame `frame` (the server's reading's; the last frame here if none): when sending
   * starts, the lead before it goes out first. */
  trigger(frame?: number): void {
    this.triggerAt = frame ?? this.frameNo;
    this.triggeredOn = this.frameNo;
  }

  /** The server's VOX reading of a frame (TxVox): to VOX, as a frame's own level is without `serverVox`. */
  voxReading(r: VoxReading): void {
    if (!this.measured || !this.running) return;
    this.voxAt = performance.now();
    this.gateDb = r.gateDbfs;
    this.gateWas = r.gateOpen;
    if (!this.isServerVox) return;
    this.voxDb = r.levelDbfs;
    // (its number as a 32-bit count, taken as the nearest to the frames here: the count wraps)
    this.onVox(r.levelDbfs, r.gateOpen, this.frameNo - ((this.frameNo - r.frame) | 0));
  }

  /** The noise gate as the server's last VOX reading had it (dBFS, open), if one came lately. */
  get gateReading(): { level: number; open: boolean } | null {
    return this.measured && performance.now() - this.voxAt < READING_MS ? { level: this.gateDb, open: this.gateWas } : null;
  }

  /** A frame captured, or the server computer's (`n`: its number). */
  private frame(x: Float32Array, n?: number): void {
    let p = 0;
    for (const v of x) p = Math.max(p, Math.abs(v));
    this.level = 20 * Math.log10(Math.max(p, 1e-6));
    this.spectrum.push(x);
    this.frameNo = n ?? this.frameNo + 1;
    this.onCapture?.(x);
    this.history.push(x);
    if (this.history.length > HISTORY) this.history.shift();
    if (!this.isServerVox) {
      this.voxDb = voxLevel(x);
      this.onVox(this.voxDb, true, this.frameNo);
    } else if (performance.now() - this.voxAt > READING_MS) this.voxDb = -120;
    const start = this.sending && !this.wasSending;
    this.wasSending = this.sending;
    if (!this.sending) {
      // (A trigger that didn't lead to sending within 100 ms is stale: VOX let go, or wasn't allowed to key.)
      if (this.triggerAt !== null && this.frameNo - this.triggeredOn > 5) this.triggerAt = null;
      // (VOX listening through the server: the frame to it for VOX only; the server computer's it has already)
      if (this.measured && !this.hostOn) this.send(x, FLAG_VOX | FLAG_VOX_ONLY);
      return;
    }
    // From `leadMs` before the trigger up to this frame (VOX's decision may have taken a frame or two to act on).
    const back = start && this.triggerAt !== null ? Math.max(0, Math.min(this.history.length - 1, this.frameNo - (this.triggerAt - Math.round(this.leadMs / 20)))) : 0;
    this.triggerAt = null;
    if (this.hostOn) {
      // (the server gives the transmitter the device's frames from the lead's first on, then each as it comes)
      if (!this.hostSending) {
        this.hostSending = true;
        this.hostFrom = (this.frameNo - back) >>> 0;
        this.tellHost();
      }
      return;
    }
    // (the lead's frames VOX has measured already: for the transmitter only)
    if (back > 0) for (const h of this.history.slice(this.history.length - 1 - back, -1)) this.send(h, 0);
    this.send(x, this.measured ? FLAG_VOX : 0);
  }

  private send(x: Float32Array, flags: number): void {
    if (this.enc && this.enc.state === 'configured') {
      const d = new AudioData({ format: 'f32', sampleRate: 48_000, numberOfFrames: x.length, numberOfChannels: 1, timestamp: this.ts, data: new Float32Array(x) });
      this.encoding.push({ ts: this.ts, flags, frame: this.frameNo >>> 0 });
      if (this.encoding.length > HISTORY) this.encoding.shift();
      this.ts += 20_000;
      this.enc.encode(d);
      d.close();
      return;
    }
    const b = new Uint8Array(x.length * 2);
    const dv = new DataView(b.buffer);
    x.forEach((v, i) => dv.setInt16(2 * i, Math.max(-32767, Math.min(32767, Math.round(v * 32767))), true));
    this.onFrame(0, b, flags, this.frameNo >>> 0);
  }

  /** A frame from elsewhere (the voice keyer), sent now whatever `sending` says. */
  inject(x: Float32Array): void {
    if (this.codec === 'opus' && typeof AudioEncoder !== 'undefined') {
      if (!this.injEnc || this.injEnc.state === 'closed') {
        try {
          const enc = new AudioEncoder({
            output: (chunk) => {
              const b = new Uint8Array(chunk.byteLength);
              chunk.copyTo(b);
              this.onFrame(1, b, 0, 0);
            },
            error: () => {
              this.injEnc = null;
            },
          });
          enc.configure({
            codec: 'opus',
            sampleRate: 48_000,
            numberOfChannels: 1,
            bitrate: 128_000,
            opus: { frameDuration: 20_000, complexity: 10, signal: 'voice' } as never,
          } as AudioEncoderConfig);
          this.injEnc = enc;
        } catch {
          this.injEnc = null;
        }
      }
      if (this.injEnc && this.injEnc.state === 'configured') {
        const d = new AudioData({ format: 'f32', sampleRate: 48_000, numberOfFrames: x.length, numberOfChannels: 1, timestamp: this.injTs, data: new Float32Array(x) });
        this.injTs += 20_000;
        this.injEnc.encode(d);
        d.close();
        return;
      }
    }
    const b = new Uint8Array(x.length * 2);
    const dv = new DataView(b.buffer);
    x.forEach((v, i) => dv.setInt16(2 * i, Math.max(-32767, Math.min(32767, Math.round(v * 32767))), true));
    this.onFrame(0, b, 0, 0);
  }

  stop(): void {
    this.gen++;
    this.sending = false;
    if (this.hostOn) {
      this.hostOn = false;
      this.hostSending = false;
      this.tellHost();
    }
    this.hostDec?.close();
    this.hostDec = null;
    this.node?.disconnect();
    this.stream?.getTracks().forEach((t) => t.stop());
    void this.ctx?.close();
    this.enc?.close();
    this.ctx = null;
    this.node = null;
    this.stream = null;
    this.enc = null;
    this.level = -120;
    this.voxDb = -120;
    this.history = [];
    this.encoding = [];
    this.voxAt = -Infinity;
    this.triggerAt = null;
    this.wasSending = false;
  }
}

/** What an encoded frame (its time) was sent as: the entry with its time, those before it dropped (their output never
 * came); none with it, the oldest (an encoder's times not its input's). Nothing known: for the transmitter, no number. */
export function encoded(q: { ts: number; flags: number; frame: number }[], ts: number): { flags: number; frame: number } {
  const i = q.findIndex((e) => e.ts === ts);
  const e = i >= 0 ? q.splice(0, i + 1).at(-1) : q.shift();
  return e ? { flags: e.flags, frame: e.frame } : { flags: 0, frame: 0 };
}
