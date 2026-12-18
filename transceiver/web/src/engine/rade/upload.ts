// A receiver's decoded RADE speech up to the server, for the server computer's device the receiver plays on
// (HostAudioRoute.page_audio): 48 kHz mono in 20 ms frames, Opus (WebCodecs, as the microphone's) or PCM s16le where
// the browser has no encoder. Each frame is the receive audio's header with type 0x25 (wire meters.rs).

export const TYPE_PAGE_AUDIO = 0x25;
const FRAME = 960;
const CODEC_PCM = 0;
const CODEC_OPUS = 1;

/** A frame's bytes: the 16-byte header, then the payload. */
export function frame(receiver: number, seq: number, codec: number, payload: Uint8Array): Uint8Array<ArrayBuffer> {
  const f = new Uint8Array(16 + payload.length);
  const dv = new DataView(f.buffer);
  f[0] = TYPE_PAGE_AUDIO;
  f[1] = 16;
  dv.setUint16(2, receiver, true);
  dv.setUint16(4, seq & 0xffff, true);
  f[6] = codec;
  f[14] = 3; // 48 kHz
  f[15] = 1 | (codec === CODEC_OPUS ? 1 << 4 : 0);
  f.set(payload, 16);
  return f;
}

export class SpeechUpload {
  private enc: AudioEncoder | null = null;
  private pend = new Float32Array(FRAME);
  private have = 0;
  private seq = 0;
  private ts = 0;

  constructor(
    private readonly receiver: number,
    private readonly send: (f: Uint8Array<ArrayBuffer>) => void,
  ) {
    if (typeof AudioEncoder === 'undefined') return;
    try {
      const enc = new AudioEncoder({
        output: (chunk) => {
          const b = new Uint8Array(chunk.byteLength);
          chunk.copyTo(b);
          this.send(frame(this.receiver, this.seq++, CODEC_OPUS, b));
        },
        error: () => {
          this.enc = null;
        },
      });
      enc.configure({ codec: 'opus', sampleRate: 48_000, numberOfChannels: 1, bitrate: 64_000, opus: { frameDuration: 20_000, complexity: 5, signal: 'voice' } as never } as AudioEncoderConfig);
      this.enc = enc;
    } catch {
      this.enc = null;
    }
  }

  /** Speech (48 kHz mono) as it's decoded: sent in whole frames. */
  push(x: Float32Array): void {
    let at = 0;
    while (at < x.length) {
      const n = Math.min(FRAME - this.have, x.length - at);
      this.pend.set(x.subarray(at, at + n), this.have);
      this.have += n;
      at += n;
      if (this.have === FRAME) {
        this.out(this.pend);
        this.have = 0;
      }
    }
  }

  private out(x: Float32Array): void {
    if (this.enc && this.enc.state === 'configured') {
      const d = new AudioData({ format: 'f32', sampleRate: 48_000, numberOfFrames: FRAME, numberOfChannels: 1, timestamp: this.ts, data: x.slice() });
      this.ts += 20_000;
      this.enc.encode(d);
      d.close();
      return;
    }
    const b = new Uint8Array(FRAME * 2);
    const dv = new DataView(b.buffer);
    for (let i = 0; i < FRAME; i++) dv.setInt16(2 * i, Math.round(Math.max(-1, Math.min(1, x[i]!)) * 32767), true);
    this.send(frame(this.receiver, this.seq++, CODEC_PCM, b));
  }

  close(): void {
    if (this.enc && this.enc.state !== 'closed') this.enc.close();
    this.enc = null;
  }
}
