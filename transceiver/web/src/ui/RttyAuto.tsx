// RTTY QSOs worked by themselves (engine/rttyauto.ts), in the RTTY window: Run CQ and Answer start one, and one line says
// what it's doing. The messages are the memories below it.

import { useEffect, useState, useSyncExternalStore } from 'react';
import type { RttyInstance } from '../engine/decoders/rtty';
import * as M from '../engine/cwmem';
import * as P from '../engine/prefs';
import * as LB from '../engine/logbook';
import * as vfo from '../engine/vfo';
import { useStation } from '../engine/station';
import { MAX_CALLS, MAX_CQS } from '../engine/rttyseq';
import { RttyAuto as Auto, pageEnv, type AutoState } from '../engine/rttyauto';
import { useStore } from '../store';

const none = () => () => {};
const noState = () => null;

/** What it's doing, in a few words. */
export function doing(s: AutoState): string {
  const who = s.their;
  const got = [s.got.rst, s.got.exch].filter(Boolean).join(' ');
  switch (s.phase) {
    case 'cq':
      return s.cqs > 1 ? `Calling CQ · ${s.cqs} of ${MAX_CQS}` : 'Calling CQ';
    case 'calling':
      return `Calling ${who} · ${s.tries} of ${MAX_CALLS}`;
    case 'busy':
      return `${who} is working ${s.other || 'another station'}: waiting`;
    case 'exchange':
      return s.running ? `Working ${who}: waiting for the exchange` : got ? `Working ${who} (${got}): waiting for TU` : `Working ${who}`;
    case 'idle':
      return '';
  }
}

export function RttyAutoRow({ rx, inst, can, onBusy }: { rx: number; inst: RttyInstance | undefined; can: boolean; /** Working QSOs by itself, or not. */ onBusy?: (b: boolean) => void }) {
  const [auto, setAuto] = useState<Auto | null>(null);
  const [keepOn, setKeepOn] = useState(() => P.get('rttyKeepOn'));
  useEffect(() => {
    if (!inst) return;
    const a = new Auto(inst, pageEnv(() => vfo.rxHz(useStore.getState().receivers[rx]?.params), () => P.get('rttyKeepOn')));
    setAuto(a);
    return () => {
      a.close();
      setAuto(null);
    };
  }, [inst, rx]);
  const s = useSyncExternalStore(auto?.subscribe ?? none, auto?.get ?? noState);
  const busy = !!s && s.phase !== 'idle';
  useEffect(() => onBusy?.(busy), [busy, onBusy]);
  // (the transmitter moved to another receiver, or out of USB)
  useEffect(() => {
    if (!can) auto?.stop('stopped: not transmitting here');
  }, [can, auto]);
  const station = useStation();
  const bookCall = LB.useLog((st) => LB.activeBook(st)?.station_call ?? '');
  const typed = useSyncExternalStore(M.subscribeCall, () => M.getCall(M.RTTY_BOOK));
  if (!auto || !s) return null;
  return (
    <RowView
      s={s}
      can={can}
      me={station.call || bookCall}
      typed={typed}
      keepOn={keepOn}
      onRun={() => auto.run()}
      onAnswer={(call, hz) => {
        M.setCall(call, M.RTTY_BOOK);
        auto.answer(call, hz);
      }}
      onStop={() => auto.stop()}
      onSettle={(log) => auto.settle(log)}
      onKeepOn={(v) => {
        setKeepOn(v);
        P.put('rttyKeepOn', v);
      }}
      onStation={() => useStore.getState().set({ stationOpen: true })}
    />
  );
}

/** The row itself. A call in "Their call" is who Answer calls; else the newest CQ heard. */
export function RowView({
  s,
  can,
  me,
  typed,
  keepOn,
  onRun,
  onAnswer,
  onStop,
  onSettle,
  onKeepOn,
  onStation,
}: {
  s: AutoState;
  can: boolean;
  me: string;
  typed: string;
  keepOn: boolean;
  onRun: () => void;
  onAnswer: (call: string, hz?: number) => void;
  onStop: () => void;
  onSettle: (log: boolean) => void;
  onKeepOn: (v: boolean) => void;
  onStation: () => void;
}) {
  if (!me)
    return (
      <div className="txrow rttyauto">
        <button className="btn" onClick={onStation}>
          Set your callsign
        </button>
        <span className="rttyauto-say">to have QSOs worked for you: Run CQ, or answer one</span>
      </div>
    );
  const on = s.phase !== 'idle';
  const to = typed || s.cq?.call || '';
  const hz = s.cq && s.cq.call === to ? s.cq.hz : undefined;
  return (
    <div className="txrow rttyauto" role="group" aria-label="Work a QSO by itself">
      {on ? (
        <button className="btn rtty-halt" onClick={onStop} title="Stop working it, and drop what’s still to go">
          Stop
        </button>
      ) : (
        <>
          <button className="btn" disabled={!can} onClick={onRun} title="Call CQ and work who answers, with the messages below: the exchange, asking again if it isn’t read, TU, and the QSO logged. It transmits by itself until you stop it">
            Run CQ
          </button>
          <button
            className="btn"
            disabled={!can || !to}
            onClick={() => onAnswer(to, hz)}
            title={to ? `Call ${to} and work the QSO: the exchange, then logged once they confirm` : 'Lights up when a CQ is read, or click a callsign in the text'}
          >
            {to ? `Answer ${to}` : 'Answer'}
          </button>
        </>
      )}
      <span className={`rttyauto-say ${on ? 'on' : ''}`} role="status">
        {on ? doing(s) : s.note ? s.note[0]!.toUpperCase() + s.note.slice(1) : to ? '' : 'or answer a CQ, once one is read'}
        {on && s.note.startsWith('logged') && <span className="rttyauto-logged"> · {s.note}</span>}
      </span>
      {s.unconfirmed && (
        <>
          <button className="btn" onClick={() => onSettle(true)} title={`Both exchanges went, but ${s.unconfirmed.call} wasn’t heard to say so`}>
            Log it
          </button>
          <button className="btn" onClick={() => onSettle(false)}>
            Don’t
          </button>
        </>
      )}
      {(!on || s.running) && (
        <label className="dec-check" title="After each QSO, listen for the next caller and call CQ again. Off: one QSO, then stop">
          <input type="checkbox" checked={keepOn} onChange={(e) => onKeepOn(e.target.checked)} />
          Keep running
        </label>
      )}
    </div>
  );
}
