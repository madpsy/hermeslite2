// The sequencer against WSJT-X's behaviour: cases worked out from its source (mainwindow.cpp, 3.0.2), each a
// state, an input (a double-click, a decode, a transmission's start, a key...) and what WSJT-X does.

import { describe, expect, it } from 'vitest';
import cases from './ftseq.cases.json';
import { FtSeq, type Decode, type Mod, type SeqSettings, type SeqState } from './ftseq';

interface Input {
  kind: string;
  decode?: Decode & { modeChar?: string };
  moreDecodes?: Decode[];
  modifiers?: Mod[];
  rpt?: number;
  dxCall?: string;
  unconditional?: boolean;
  times?: number;
  n?: number;
  key?: string;
  txOutsideSpan?: boolean;
  steps?: { input: Input; expect: Record<string, unknown> }[];
}

interface Case {
  name: string;
  settings: Partial<SeqSettings>;
  state: Partial<SeqState>;
  input: Input;
  expect?: Record<string, unknown>;
}

function run(w: FtSeq, i: Input): void {
  switch (i.kind) {
    case 'doubleClick':
      w.doubleClick(i.decode!, i.modifiers ?? []);
      return;
    case 'decode':
      for (const d of [i.decode!, ...(i.moreDecodes ?? [])]) w.onDecode(d);
      return;
    case 'txStart':
      w.txStart();
      return;
    case 'genStdMsgs':
      if (i.dxCall !== undefined) w.setDxCall(i.dxCall);
      w.genStdMsgs(String(i.rpt ?? 0), i.unconditional ?? false);
      return;
    case 'toggleTx4':
      for (let k = 0; k < (i.times ?? 1); k++) w.toggleTx4();
      return;
    case 'minuteTick':
      for (let k = 0; k < (i.times ?? 1); k++) w.minuteTick();
      return;
    case 'guiTick':
      w.guiTick();
      return;
    case 'haltTx':
      w.haltTx();
      return;
    case 'txButton':
      w.txButton(i.n!);
      return;
    case 'genStdMsgsButton':
      w.genStdMsgsButton();
      return;
    case 'key':
      w.key(i.key!);
      return;
    case 'tune':
      w.tune();
      return;
    case 'bandChange':
      w.bandChange(i.txOutsideSpan!);
      return;
    case 'txToRx':
      w.txFreq = w.rxFreq;
      return;
    case 'rxToTx':
      w.rxFreq = w.txFreq;
      return;
    default:
      throw new Error(`no input ${i.kind}`);
  }
}

function check(w: FtSeq, want: Record<string, unknown>): void {
  const snap = w.snap() as Record<string, unknown>;
  for (const [k, v] of Object.entries(want)) {
    if (k === 'trace') continue;
    if (k === 'settingsAfter') {
      for (const [sk, sv] of Object.entries(v as Record<string, unknown>)) expect((w.s as unknown as Record<string, unknown>)[sk], `setting ${sk}`).toEqual(sv);
      continue;
    }
    expect(snap[k], k).toEqual(v);
  }
}

describe('FT8/FT4 sequencing as WSJT-X', () => {
  for (const c of cases as unknown as Case[]) {
    it(c.name, () => {
      // (the cases are WSJT-X's own: Enable Tx off after a 73, and the log at their 73 after my RRR, as it has it)
      const w = new FtSeq({ ...c.settings, afterQso: 'stop', afterMaxCalls: 'stop', logOnRrr: false }, c.state);
      if (c.input.kind === 'sequence') {
        c.input.steps!.forEach((st, n) => {
          run(w, st.input);
          try {
            check(w, st.expect);
          } catch (e) {
            throw new Error(`step ${n + 1} (${st.input.kind} ${st.input.decode?.message ?? ''}): ${(e as Error).message}`);
          }
        });
      } else {
        run(w, c.input);
        check(w, c.expect!);
      }
    });
  }
});
