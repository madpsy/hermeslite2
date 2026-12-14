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
