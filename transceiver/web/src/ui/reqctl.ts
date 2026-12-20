// Requests to the server that are answered by their id (a check of an address, a save): the answer, or the server's
// error, as a promise. Shared by the UberSDR and KiwiSDR (Offload) windows, whose answers come by one route.

import { useStore } from '../store';
import type { ServerMessage } from '../wire/gen/control_pb';

export type Msg = ServerMessage['msg'];
type Reply = { ok: true; msg: Msg } | { ok: false; error: string };

const pending = new Map<number, (r: Reply) => void>();

export function request(m: unknown, timeoutMs = 20_000): Promise<Msg> {
  const id = useStore.getState().send(m as never);
  return new Promise((resolve, reject) => {
    if (typeof id !== 'number') return reject(new Error('not connected'));
    const t = window.setTimeout(() => {
      pending.delete(id);
      reject(new Error('the server didn’t answer'));
    }, timeoutMs);
    pending.set(id, (r) => {
      window.clearTimeout(t);
      if (r.ok) resolve(r.msg);
      else reject(new Error(r.error));
    });
  });
}

/** An answer to one of these requests (taken: true), from the socket. */
export function reply(reqId: number, msg: Msg): boolean {
  const f = pending.get(reqId);
  if (!f) return false;
  pending.delete(reqId);
  if (msg.case === 'error') f({ ok: false, error: msg.value.message });
  else f({ ok: true, msg });
  return true;
}
