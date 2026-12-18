// /ws/rx: framing, the control messages and dispatch.

import { create, fromBinary, toBinary } from '@bufbuild/protobuf';
import {
  ClientMessageSchema,
  ServerMessageSchema,
  type ClientMessage,
  type ServerMessage,
} from './gen/control_pb';
import { LineDecoder, parseHeader, type LineHeader } from './spectrum';
import { kv } from '../engine/kv';
import { askBlocked, blocked, CLOSED_BLOCKED } from './blocked';

export const SUBPROTOCOL_RX = 'hl2trx.rx.v1';
const TYPE_CONTROL = 0x01;
const TYPE_SPECTRUM = 0x10;

type ClientMsg = ClientMessage['msg'];

export interface AudioHeader {
  receiver: number;
  seq: number;
  codec: number;
  flags: number;
  rate: number;
  channels: number;
  /** When the first sample the payload represents was at the antenna, ms since the Unix epoch (the server's clock);
   * NaN when the server doesn't say (an older server, or the radio's time not known yet). */
  utcMs: number;
}

export interface MeterEntry {
  subject: number;
  kind: number;
  flags: number;
  value: number;
  peak: number;
}

export interface RxHandlers {
  onControl(m: ServerMessage): void;
  onAudio(h: AudioHeader, payload: Uint8Array): void;
  /** A frame of the skimmer's I/Q, whole (its reader is in a worker). */
  onSkim(frame: ArrayBuffer): void;
  onMeters(entries: MeterEntry[]): void;
  onLine(h: LineHeader, d: LineDecoder): void;
  onState(connected: boolean): void;
}

export class RxSocket {
  private ws: WebSocket | null = null;
  private reqId = 1;
  private decoders = new Map<number, LineDecoder>();
  private retry = 500;
  private stopped = false;
  bytes = 0;
  desyncs = 0;

  constructor(private h: RxHandlers) {}

  connect(): void {
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}/ws/rx`, [SUBPROTOCOL_RX]);
    ws.binaryType = 'arraybuffer';
    this.ws = ws;
    let opened = false;
    ws.onopen = () => {
      opened = true;
      this.retry = 500;
      this.decoders.clear();
      this.h.onState(true);
      this.send({
        case: 'hello',
        value: {
          protocolMinor: 0,
          client: 'hl2trx-web 0.1',
          screenPx: Math.round(screen.width * devicePixelRatio),
          session: loadSession(),
          profile: kv.session?.id ?? '',
        },
      } as ClientMsg);
    };
    ws.onmessage = (ev) => this.receive(ev.data as ArrayBuffer);
    ws.onclose = (ev) => {
      this.h.onState(false);
      this.ws = null;
      if (ev.code === CLOSED_BLOCKED) {
        this.stopped = true;
        return blocked();
      }
      if (!opened && !this.stopped) askBlocked();
      if (!this.stopped) {
        setTimeout(() => !this.stopped && this.connect(), this.retry);
        this.retry = Math.min(this.retry * 2, 5000);
      }
    };
  }

  /** Connected now (a message sent would go). */
  get open(): boolean {
    return this.ws?.readyState === WebSocket.OPEN;
  }

  close(): void {
    this.stopped = true;
    this.ws?.close();
  }

  /** Every message on its way out (RADE's sideband: engine/rade/sideband.ts). */
  rewrite: ((m: ClientMsg) => ClientMsg) | null = null;

  send(msg: ClientMsg): number {
    if (this.rewrite) msg = this.rewrite(msg);
    const reqId = this.reqId++;
    const body = toBinary(ClientMessageSchema, create(ClientMessageSchema, { reqId, msg }));
    const f = new Uint8Array(2 + body.length);
    f[0] = TYPE_CONTROL;
    f[1] = 2;
    f.set(body, 2);
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(f);
    return reqId;
  }

  /** A frame of another type, page to server (0x25: a receiver's audio made here), as built; dropped while the
   * socket is behind. */
  sendFrame(f: Uint8Array<ArrayBuffer>): void {
    if (this.ws?.readyState === WebSocket.OPEN && this.ws.bufferedAmount < 64_000) this.ws.send(f);
  }

  private receive(buf: ArrayBuffer): void {
    this.bytes += buf.byteLength;
    if (buf.byteLength < 2) return;
    const dv = new DataView(buf);
    const type = dv.getUint8(0);
    const hlen = dv.getUint8(1);
    if (hlen < 2 || hlen > buf.byteLength) return;
    if (type === TYPE_CONTROL) {
      this.h.onControl(fromBinary(ServerMessageSchema, new Uint8Array(buf, hlen)));
    } else if (type === 0x20 && hlen >= 16) {
      const rc = dv.getUint8(14);
      this.h.onAudio(
        {
          receiver: dv.getUint16(2, true),
          seq: dv.getUint16(4, true),
          codec: dv.getUint8(6),
          flags: dv.getUint8(7),
          rate: rc === 1 ? 12000 : rc === 2 ? 24000 : 48000,
          channels: dv.getUint8(15) & 15,
          utcMs: hlen >= 24 ? stampMs(dv.getBigInt64(16, true)) : NaN,
        },
        new Uint8Array(buf, hlen),
      );
    } else if (type === 0x24) {
      this.h.onSkim(buf);
    } else if (type === 0x30 && hlen >= 12) {
      const n = dv.getUint8(10);
      const size = dv.getUint8(11);
      const entries: MeterEntry[] = [];
      for (let i = 0; i < n; i++) {
        const o = hlen + i * size;
        if (o + 8 > buf.byteLength) break;
        entries.push({
          subject: dv.getUint16(o, true),
          kind: dv.getUint8(o + 2),
          flags: dv.getUint8(o + 3),
          value: dv.getInt16(o + 4, true),
          peak: dv.getInt16(o + 6, true),
        });
      }
      this.h.onMeters(entries);
    } else if (type === TYPE_SPECTRUM) {
      const h = parseHeader(dv);
      if (!h) return;
      let d = this.decoders.get(h.viewId);
      if (!d) this.decoders.set(h.viewId, (d = new LineDecoder()));
      const r = d.apply(buf, h);
      if (r === 'ok') this.h.onLine(h, d);
      else if (r === 'desync' || r === 'bad') {
        this.desyncs++;
        this.send({ case: 'keyframeRequest', value: { viewId: h.viewId } } as ClientMsg);
      }
    }
  }
}

// The connection's session id: presented again on a reconnect, it finds this page's radio. Kept in memory only (the
// browser keeps nothing; a reload chooses the saved session again, which finds the radio by its name).
let connection: Uint8Array = new Uint8Array(0);

export function loadSession(): Uint8Array {
  return connection;
}

export function saveSession(b: Uint8Array): void {
  connection = b;
}

/** An audio header's stamp (ns since the epoch; 0: none) as ms. */
function stampMs(ns: bigint): number {
  return ns > 0n ? Number(ns / 1000n) / 1000 : NaN;
}
