import { describe, expect, it } from 'vitest';
import { create, toBinary } from '@bufbuild/protobuf';
import { ClientMessageSchema, Mode, ReceiverParamsSchema, type ClientMessage, type ReceiverParams } from '../../wire/gen/control_pb';
import { chosen, withSql } from './sql';

const upd = (receiverId: number, params: Partial<ReceiverParams>) => ({ case: 'receiverUpdate', value: { receiverId, params } }) as ClientMessage['msg'];
const sqOf = (m: ClientMessage['msg']) => (m.case === 'receiverUpdate' || m.case === 'receiverCreate' ? m.value.params?.squelch : undefined);

describe("RADE's squelch", () => {
  it('on going into RADE, back as it was on leaving, the rest untouched', () => {
    let cur: Partial<ReceiverParams> = { mode: Mode.USB, squelch: { on: false, snrDb: 6, hangMs: 300 } as never };
    const get = () => cur as ReceiverParams;
    const into = withSql(upd(1, { mode: Mode.RADE }), get, true);
    expect(sqOf(into)).toMatchObject({ on: true, snrDb: 6, hangMs: 300 });
    cur = { ...cur, mode: Mode.RADE, squelch: { on: true, snrDb: 6, hangMs: 300 } as never };
    // (in RADE: a tune, nothing added)
    const tune = upd(1, { freqMhz: 7177n } as never);
    expect(withSql(tune, get, true)).toBe(tune);
    // (in RADE again: not a change of mode)
    const again = upd(1, { mode: Mode.RADE });
    expect(withSql(again, get, true)).toBe(again);
    expect(sqOf(withSql(upd(1, { mode: Mode.LSB }), get, true))).toMatchObject({ on: false });
    // (a message that sets the squelch itself: as it is)
    cur = { mode: Mode.USB };
    const own = upd(1, { mode: Mode.RADE, squelch: { on: false, snrDb: 10, hangMs: 500 } as never });
    expect(withSql(own, get, true)).toBe(own);
  });

  it('sends: the change a message already (as a mode button makes it), the squelch one too', () => {
    const get = () => ({ mode: Mode.USB }) as ReceiverParams;
    const m = { case: 'receiverUpdate', value: { receiverId: 3, params: create(ReceiverParamsSchema, { mode: Mode.RADE }) } } as ClientMessage['msg'];
    const out = withSql(m, get, true);
    expect(() => toBinary(ClientMessageSchema, create(ClientMessageSchema, { msg: out }))).not.toThrow();
    expect(sqOf(out)?.on).toBe(true);
  });

  it('as the operator last left it in RADE; a new receiver in RADE too', () => {
    const get = () => ({ mode: Mode.USB }) as ReceiverParams;
    expect(sqOf(withSql(upd(2, { mode: Mode.RADE }), get, false))).toMatchObject({ on: false, snrDb: 10, hangMs: 500 });
    const made = withSql({ case: 'receiverCreate', value: { params: { mode: Mode.RADE } } } as never, get, true);
    expect(sqOf(made)).toMatchObject({ on: true });
    const rade = (on: boolean) => ({ mode: Mode.RADE, squelch: { on } }) as ReceiverParams;
    expect(chosen(rade(false), rade(true))).toBe(false);
    expect(chosen(rade(true), rade(false))).toBe(true);
    expect(chosen(rade(true), rade(true))).toBeUndefined();
    // (going in or out: not the operator's choice)
    expect(chosen(rade(true), { mode: Mode.USB } as ReceiverParams)).toBeUndefined();
    expect(chosen({ mode: Mode.USB } as ReceiverParams, rade(true))).toBeUndefined();
  });
});
