// A receiver's squelch (its SQL) in RADE: silence until the decoder finds a signal, on when a receiver goes into
// RADE (as the operator last left it in RADE: on to begin with), and put back as it was when the receiver leaves
// RADE (SQL in SSB is the ordinary squelch). Every receiver change passes through `withSql`, whatever built it.

import { create } from '@bufbuild/protobuf';
import { Mode, SquelchSchema, type ClientMessage, type ReceiverParams } from '../../wire/gen/control_pb';

/** Each receiver's squelch before it went into RADE. */
const before = new Map<number, boolean>();

/** A receiver change with the squelch RADE wants: `on` going into RADE, the one from before leaving it (the message
 *  as it was when there's nothing to change, or it sets the squelch itself). `current`: the receiver as it is. */
export function withSql(m: ClientMessage['msg'], current: (rx: number) => ReceiverParams | undefined, on: boolean): ClientMessage['msg'] {
  if (m.case !== 'receiverUpdate' && m.case !== 'receiverCreate') return m;
  const p = m.value.params;
  if (!p || p.mode === undefined || p.squelch !== undefined) return m;
  const id = m.case === 'receiverUpdate' ? m.value.receiverId : undefined;
  const cur = id === undefined ? undefined : current(id);
  // (a message, not a plain object: `p` may be one already, whose fields are then sent as they are)
  const squelch = (v: boolean) => create(SquelchSchema, { on: v, snrDb: cur?.squelch?.snrDb ?? 10, hangMs: cur?.squelch?.hangMs ?? 500 });
  const sq = (v: boolean) => ({ ...m, value: { ...m.value, params: { ...p, squelch: squelch(v) } } }) as ClientMessage['msg'];
  if (p.mode === Mode.RADE && cur?.mode !== Mode.RADE) {
    if (id !== undefined) before.set(id, cur?.squelch?.on ?? false);
    return sq(on);
  }
  if (id !== undefined && p.mode !== Mode.RADE && cur?.mode === Mode.RADE) {
    const was = before.get(id) ?? false;
    before.delete(id);
    return sq(was);
  }
  return m;
}

/** A squelch switched by the operator on a receiver that stays in RADE: what it's to be next time. */
export function chosen(now: ReceiverParams | undefined, was: ReceiverParams | undefined): boolean | undefined {
  if (now?.mode !== Mode.RADE || was?.mode !== Mode.RADE) return undefined;
  const a = !!now.squelch?.on;
  return a !== !!was.squelch?.on ? a : undefined;
}
