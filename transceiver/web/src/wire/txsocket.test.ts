import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { fromBinary } from '@bufbuild/protobuf';
import { ClientMessageSchema } from './gen/control_pb';
import { TxSocket } from './txsocket';

// A WebSocket that opens and closes when told, and keeps what was sent.
class FakeWs {
  static OPEN = 1;
  static all: FakeWs[] = [];
  readyState = 0;
  binaryType = '';
  sent: Uint8Array[] = [];
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((ev: { data: ArrayBuffer }) => void) | null = null;
  constructor(public url: string) {
    FakeWs.all.push(this);
  }
  send(b: Uint8Array) {
    this.sent.push(b);
  }
  close() {
    this.readyState = 3;
    this.onclose?.();
  }
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
}

const helloSessions = (w: FakeWs) =>
  w.sent.map((b) => fromBinary(ClientMessageSchema, b.subarray(b[1]))).filter((m) => m.msg.case === 'hello').map((m) => (m.msg.value as { session: Uint8Array }).session[0]);

beforeEach(() => {
  FakeWs.all = [];
  vi.useFakeTimers();
  vi.stubGlobal('WebSocket', FakeWs);
  vi.stubGlobal('location', { protocol: 'http:', host: 'localhost' });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

test('a server restart: the new session from /ws/rx is the one said hello with, whatever retries were pending', () => {
  const s = new TxSocket({ onStatus() {}, onError() {}, onState() {} });
  s.connect(new Uint8Array([1]));
  FakeWs.all[0]!.open();
  expect(helloSessions(FakeWs.all[0]!)).toEqual([1]);
  // The server goes: the socket closes, a retry is pending; /ws/rx comes back first, with a new session.
  FakeWs.all[0]!.close();
  s.connect(new Uint8Array([2]));
  expect(FakeWs.all.length).toBe(2);
  // The retry comes due while the new socket opens: it neither opens another nor brings the old session back.
  vi.advanceTimersByTime(10_000);
  expect(FakeWs.all.length).toBe(2);
  FakeWs.all[1]!.open();
  expect(helloSessions(FakeWs.all[1]!)).toEqual([2]);
  // A later drop retries with the session it has now.
  FakeWs.all[1]!.close();
  vi.advanceTimersByTime(10_000);
  expect(FakeWs.all.length).toBe(3);
  FakeWs.all[2]!.open();
  expect(helloSessions(FakeWs.all[2]!)).toEqual([2]);
});

test('a mic frame carries its VOX flags and number; the server’s VOX reading comes to its handler', async () => {
  const { create, toBinary } = await import('@bufbuild/protobuf');
  const { ServerMessageSchema } = await import('./gen/control_pb');
  const got: { frame: number; levelDbfs: number; gateOpen: boolean }[] = [];
  const s = new TxSocket({ onStatus() {}, onError() {}, onState() {}, onVox: (v) => void got.push(v) });
  s.connect(new Uint8Array([1]));
  const w = FakeWs.all[0]!;
  w.open();
  s.sendMic(1, new Uint8Array([9, 9]), 12, 0x01020304);
  const f = w.sent.at(-1)!;
  expect([f[0], f[1], f[6], f[7]]).toEqual([0x21, 16, 1, 12]);
  expect(new DataView(f.buffer).getUint32(8, true)).toBe(0x01020304);
  expect([...f.subarray(16)]).toEqual([9, 9]);
  // (as before for a frame that says nothing of VOX: zeros)
  s.sendMic(0, new Uint8Array([1]));
  expect([...w.sent.at(-1)!.subarray(7, 14)]).toEqual([0, 0, 0, 0, 0, 0, 0]);
  const body = toBinary(ServerMessageSchema, create(ServerMessageSchema, { msg: { case: 'txVox', value: { frame: 41, levelDbfs: -30, gateOpen: true, gateDbfs: -28 } } }));
  const m = new Uint8Array(2 + body.length);
  m[0] = 0x01;
  m[1] = 2;
  m.set(body, 2);
  w.onmessage!({ data: m.buffer });
  expect(got).toMatchObject([{ frame: 41, levelDbfs: -30, gateOpen: true }]);
});
