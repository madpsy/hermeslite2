// /ws/tx: the transmitter's control (settings, PTT and its lease) and the mic audio (0x21 frames).

import { create, fromBinary, toBinary } from '@bufbuild/protobuf';
import { CLOSED_BLOCKED } from './blocked';
import { ClientMessageSchema, ServerMessageSchema, type ClientMessage, type DataTxChecked, type DataTxState, type PsState, type SweepPlan, type SweepState, type TxHistoryPage, type TxHostMicState, type TxOver, type TxStatus, type TxVox } from './gen/control_pb';

export const SUBPROTOCOL_TX = 'hl2trx.tx.v1';
type ClientMsg = ClientMessage['msg'];

export const CODEC_PCM = 0;
export const CODEC_OPUS = 1;

export interface TxHandlers {
  /** `req`: the request it answers (0: none, a report of its own). */
  onStatus(s: TxStatus, req: number): void;
  /** `req`: the request it answers (0: none). */
  onError(message: string, req: number): void;
  onState(connected: boolean): void;
  /** The TX monitor's audio (0x22): codec (0 PCM, 1 Opus), payload, and its stream (0: the chain's output; 1: the
   * I/Q as sent). */
  onMonitor?(codec: number, payload: Uint8Array, stream: number): void;
  /** The PureSignal panel's measurement. */
  onPs?(s: PsState): void;
  /** A data transmission of this page's changed (its own id), or a check's answer. */
  onData?(s: DataTxState): void;
  onChecked?(c: DataTxChecked): void;
  /** The TX log: an over (`req` 0: one that just ended; else the one asked for), a page of it. */
  onOver?(o: TxOver, req: number): void;
  onHistory?(p: TxHistoryPage, req: number): void;
  onSweepPlan?(p: SweepPlan): void;
  onSweep?(s: SweepState): void;
  /** The server computer's microphone (0x23): codec, payload, the frame's number (its header's tick). */
  onHostMic?(codec: number, payload: Uint8Array, frame: number): void;
  /** VOX's reading of a microphone frame, through Input NR and the noise gate (asked for by the frame's flags, or
   * TxHostMic.vox). */
  onVox?(v: TxVox): void;
  /** The device the server computer's microphone is (or why it can't be). */
  onHostMicState?(s: TxHostMicState): void;
  /** A controller's footswitch on the server computer: PTT, as the page's own (a voice mode). */
  onCtlPtt?(on: boolean): void;
  /** An edge the server keyed from a controller, `delayMs` from now: for the sidetone. */
  onCtlSidetone?(down: boolean, delayMs: number): void;
}

/** A 0x23 frame's number: its header's tick field (bytes 8–13), a 32-bit count. */
export const hostFrameNo = (b: Uint8Array): number => (b[8]! | (b[9]! << 8) | (b[10]! << 16)) + b[11]! * 2 ** 24;

export class TxSocket {
  private ws: WebSocket | null = null;
  private reqId = 1;
  private retry = 500;
  private stopped = false;
  private seq = 0;
  private session: Uint8Array | null = null;

  constructor(private h: TxHandlers) {}

  /** Connect (or reconnect) with the session /ws/rx gave: the server finds this user's radio from it. */
  connect(session: Uint8Array): void {
    this.session = session;
    if (this.ws) {
      this.hello();
      return;
    }
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}/ws/tx`, [SUBPROTOCOL_TX]);
    ws.binaryType = 'arraybuffer';
    this.ws = ws;
    ws.onopen = () => {
      this.retry = 500;
      this.h.onState(true);
      this.hello();
    };
    ws.onmessage = (ev) => {
      const b = new Uint8Array(ev.data as ArrayBuffer);
      if (b.length >= 16 && b[0] === 0x22 && b[1]! >= 16) {
        this.h.onMonitor?.(b[6]!, b.subarray(b[1]), b[2]! | (b[3]! << 8));
        return;
      }
      if (b.length >= 16 && b[0] === 0x23 && b[1]! >= 16) {
        this.h.onHostMic?.(b[6]!, b.subarray(b[1]), hostFrameNo(b));
        return;
      }
      if (b.length < 2 || b[0] !== 0x01) return;
      const m = fromBinary(ServerMessageSchema, b.subarray(b[1]));
      if (m.msg.case === 'txStatus') this.h.onStatus(m.msg.value, m.reqId);
      else if (m.msg.case === 'psState') this.h.onPs?.(m.msg.value);
      else if (m.msg.case === 'dataTxState') this.h.onData?.(m.msg.value);
      else if (m.msg.case === 'dataTxChecked') this.h.onChecked?.(m.msg.value);
      else if (m.msg.case === 'txOver') this.h.onOver?.(m.msg.value, m.reqId);
      else if (m.msg.case === 'txHistoryPage') this.h.onHistory?.(m.msg.value, m.reqId);
      else if (m.msg.case === 'sweepPlan') this.h.onSweepPlan?.(m.msg.value);
      else if (m.msg.case === 'sweepState') this.h.onSweep?.(m.msg.value);
      else if (m.msg.case === 'txVox') this.h.onVox?.(m.msg.value);
      else if (m.msg.case === 'txHostMicState') this.h.onHostMicState?.(m.msg.value);
      else if (m.msg.case === 'ctlPtt') this.h.onCtlPtt?.(m.msg.value.on);
      else if (m.msg.case === 'ctlSidetone') this.h.onCtlSidetone?.(m.msg.value.down, m.msg.value.delayMs);
      else if (m.msg.case === 'error') this.h.onError(m.msg.value.message, m.reqId);
    };
    ws.onclose = (ev) => {
      this.h.onState(false);
      this.ws = null;
      // (this address was blocked: /ws/rx, closed with it, sees to the page)
      if (ev?.code === CLOSED_BLOCKED) this.stopped = true;
      // (the retry takes the session as it is then, and none is opened over one already there: after a server
      // restart /ws/rx's welcome brings a new session, and connects with it, while this retry may still be pending;
      // a retry holding the old one would put it back, and every hello after would be refused)
      if (!this.stopped && this.session) {
        setTimeout(() => {
          if (!this.stopped && !this.ws && this.session) this.connect(this.session);
        }, this.retry);
        this.retry = Math.min(this.retry * 2, 5000);
      }
    };
  }

  private hello(): void {
    if (!this.session) return;
    this.send({ case: 'hello', value: { protocolMinor: 0, client: 'hl2trx-web 0.1', session: this.session } } as ClientMsg);
  }

  /** The radio binding changed on /ws/rx: say hello again, so the server binds this socket to it. */
  rebind(): void {
    this.hello();
  }

  close(): void {
    this.stopped = true;
    this.ws?.close();
  }

  get open(): boolean {
    return this.ws?.readyState === WebSocket.OPEN;
  }

  /** Returns the request's id (replies carry it). */
  send(msg: ClientMsg): number {
    const reqId = this.reqId++;
    const body = toBinary(ClientMessageSchema, create(ClientMessageSchema, { reqId, msg }));
    const f = new Uint8Array(2 + body.length);
    f[0] = 0x01;
    f[1] = 2;
    f.set(body, 2);
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(f);
    return reqId;
  }

  /** One mic frame: 16-byte header (as the receive audio's), then Opus or PCM s16le, 48 kHz mono; its flags (byte
   * 7: FLAG_VOX, FLAG_VOX_ONLY) and number (the tick: the server's VOX reading names it). */
  sendMic(codec: number, payload: Uint8Array, flags = 0, frame = 0): void {
    if (this.ws?.readyState !== WebSocket.OPEN) return;
    // Behind (a slow link): drop rather than queue, the server fills the gap and counts it.
    if (this.ws.bufferedAmount > 64_000) return;
    const f = new Uint8Array(16 + payload.length);
    const dv = new DataView(f.buffer);
    f[0] = 0x21;
    f[1] = 16;
    dv.setUint16(4, this.seq++ & 0xffff, true);
    f[6] = codec;
    f[7] = flags;
    dv.setUint32(8, frame >>> 0, true);
    f[14] = 3;
    f[15] = 1 | (codec === CODEC_OPUS ? 1 << 4 : 0);
    f.set(payload, 16);
    this.ws.send(f);
  }
}
