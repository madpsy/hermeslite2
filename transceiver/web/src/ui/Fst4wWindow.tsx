// An FST4W decoder's own window, laid out as WSPR's (WsprWindow.tsx): the receiver it decodes and what it should be
// set to, the band dials, the period (2 to 30 minutes) and how far it has got, a waterfall of 1350–1650 Hz with the
// Tx frequency marked, the decodes with the path to each sender, this station's own transmissions among them (with
// the power measured through each), and the transmitting: Enable Tx, Halt Tx, Tx Next, Tx Pct, the Tx frequency and
// the power. The transmissions are chosen in the main window (fst4wtx.ts), so they go on with this window closed.

import { entitle } from '../engine/windows';
import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { NO_PACE, paceText } from '../engine/pace';
import { useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as D from '../engine/decoders/spec';
import type { Fst4wDecode, Fst4wInstance, State } from '../engine/decoders/fst4';
import { minutes, TX_HZ, type Fst4wTx, type Fst4wTxLine } from '../engine/fst4wtx';
import { nearestLevel, POWERS, RATED_W, watts } from '../engine/wsprtx';
import * as datatx from '../engine/datatx';
import { useStation } from '../engine/station';
import { Mode } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import { ReportChecks } from './ReportChecks';
import * as grids from '../engine/grids';
import * as cty from '../engine/cty';
import { beaconLines } from '../engine/ftwf';
import { useLut } from './Colours';
import { useWaterfall } from './wfcanvas';
import { fromStation, isLocator } from '../engine/maidenhead';

const NONE: State<Fst4wDecode> = { status: 'loading', decodes: [], last: null, decoding: null, pace: NO_PACE, stamped: false };
const noSub = () => () => {};
const noGet = () => NONE;
const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16).replace(':', '');
const ROWS = 1000;

function useInstance(rx: number): Fst4wInstance | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.fst4wInstance(rx);
}

export function Fst4wWindow({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'fst4w' ? spec0 : undefined;
  const receivers = useStore((s) => s.receivers);
  const r = receivers[rx];
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  const [filter, setFilter] = useState('');
  const [now, setNow] = useState(Date.now());
  const rootRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const stop = cty.onReady(() => setNow(Date.now()));
    return () => void stop();
  }, []);
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(t);
  }, []);

  const L = r ? V.letter(Object.keys(receivers).map(Number), rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const radio = useRadioName();
  useEffect(() => {
    entitle(rootRef.current?.ownerDocument, `FST4W · ${L} ${(dial / 1e3).toFixed(1)} kHz · ${radio}`);
  }, [L, dial, radio]);

  // The transmitting (in the main window: it goes on with this window closed).
  const tx = useMemo(() => (spec ? decwin.fst4wDriver(rx) : null), [rx, !!spec]);
  useSyncExternalStore(tx?.subscribe ?? noSub, tx?.getVersion ?? (() => 0));

  const rows = useMemo(() => {
    const f = filter.trim().toUpperCase();
    return (f ? st.decodes.filter((d) => d.message.includes(f)) : st.decodes).slice(-ROWS);
  }, [st.decodes, filter]);

  if (!spec) return <div className="decwin" ref={rootRef} />;

  const p = r?.params;
  const warn: string[] = [];
  if (p && p.mode !== Mode.USB) warn.push('not USB');
  const lo = p?.lowHz ?? 0;
  const hi = p?.highHz ?? 0;
  if (p && (lo > 1300 || hi < 1700)) warn.push(`passband ${(lo / 1000).toFixed(1)}–${(hi / 1000).toFixed(1)} kHz`);
  if (p?.nr?.enabled) warn.push('NR on');
  const onDial = D.onFst4wDial(dial);
  const { period, depth } = spec.opts;
  const P = period * 1000;
  const at = D.fst4wDecodeAt(period) / 12;
  const slow = paceText(st.pace, 'FST4W', P, depth);
  const frac = (now % P) / P;
  const left = Math.ceil(((at - (now % P) + P) % P) / 1000);

  let status: string;
  if (st.status === 'error') status = `The decoder failed: ${st.error ?? 'unknown'}${/fetch|import|404|load/i.test(st.error ?? '') ? ' (this build has no FST4W decoder: npm run build-fst4)' : ''}`;
  else if (st.status === 'loading') status = 'Loading the decoder…';
  else if (st.decoding !== null) status = `Decoding ${hhmm(st.decoding)}…`;
  else {
    const next = `the next decode in ${left < 100 ? `${left} s` : `${Math.round(left / 60)} min`}`;
    status = st.last ? `${hhmm(st.last.periodMs)}: ${st.last.count} decode${st.last.count === 1 ? '' : 's'} in ${(st.last.ms / 1000).toFixed(1)} s; ${next}` : `Waiting for the first whole ${minutes(period)} period`;
  }

  return (
    <div className="decwin" ref={rootRef}>
      <div className="decbar" role="group" aria-label={`FST4W on ${L}`}>
        <span className="popbar-id on" title={`Decoding receiver ${L}`}>
          {L}
        </span>
        <span className="dec-freq">{(dial / 1e3).toFixed(1)} kHz</span>
        <span className="dec-mode">FST4W</span>
        <select
          aria-label="Period"
          title="How long each transmission's period is, from the UTC hour: only stations on the same one are heard. Longer reaches weaker signals: each step, about 4 dB"
          value={period}
          onChange={(e) => decwin.setPeriod(rx, Number(e.target.value))}
        >
          {D.FST4W_PERIODS.map((x) => (
            <option key={x} value={x}>
              {minutes(x)}
            </option>
          ))}
        </select>
        <select
          aria-label="Dial"
          title="Tune to a band's FST4W dial (USB, set for the decoder)"
          value={onDial ?? ''}
          onChange={(e) => {
            const hz = Number(e.target.value);
            if (hz) decwin.tuneToDial(rx, hz);
          }}
        >
          {onDial === null && <option value="">Band…</option>}
          {D.FST4W_DIALS.map((hz) => (
            <option key={hz} value={hz}>
              {D.bandName(hz)} {(hz / 1e6).toFixed(4).replace(/0+$/, '')}
            </option>
          ))}
        </select>
        <select
          aria-label="Depth"
          title="How hard it looks: 1 fast, 2 normal, 3 the most decodes (tries each station heard before too)"
          value={depth}
          onChange={(e) => decwin.update(rx, (s) => (s.kind === 'fst4w' ? { ...s, opts: { ...s.opts, depth: Number(e.target.value) } } : s))}
        >
          {[1, 2, 3].map((n) => (
            <option key={n} value={n}>
              Depth {n}
            </option>
          ))}
        </select>
        <label className="dec-check" title="The receiver's audio uncompressed (PCM, 12 kHz, ~190 kb/s) while it decodes: Opus loses weak signals">
          <input type="checkbox" checked={spec.lossless} onChange={(e) => decwin.update(rx, (s) => ({ ...s, lossless: e.target.checked }))} />
          Lossless
        </label>
        <ReportChecks rx={rx} spec={spec} />
        <button className="btn dec-stop" title={`Stop decoding ${L} (closes this window)`} onClick={() => decwin.detach(rx)}>
          Stop
        </button>
      </div>
      {warn.length > 0 && (
        <div className="dec-warn" role="status">
          <span>
            {L} is {warn.join(', ')}: FST4W wants USB, {D.SEARCH[0] / 1000}–{D.SEARCH[1] / 1000} kHz, no NR
          </span>
          <button className="btn" title={`Set ${L} to USB, ${D.SEARCH[0] / 1000}–${D.SEARCH[1] / 1000} kHz, NR off`} onClick={() => decwin.fixReceiver(rx)}>
            Fix
          </button>
        </div>
      )}
      {slow && (
        <div className="dec-warn" role="status">
          <span>{slow}</span>
        </div>
      )}
      <div className="dec-status">
        <div className="dec-prog" title={`FST4W period: ${Math.floor((frac * P) / 1000)} of ${period} s`}>
          <div style={{ width: `${frac * 100}%` }} />
        </div>
        <span className={st.status === 'error' ? 'dec-err' : ''}>{status}</span>
        {!st.stamped && st.last && <span className="dec-err" title="The server didn't time the audio: periods are cut by this browser's clock (DT may be off)">browser clock</span>}
      </div>
      {tx && <Fst4wWaterfall inst={inst} tx={tx} period={period} />}
      <div className="dec-tools">
        <input type="search" placeholder="Filter (call, grid…)" aria-label="Filter" value={filter} onChange={(e) => setFilter(e.target.value)} />
        <span className="dec-count">{st.decodes.length} decodes</span>
        <button className="btn" onClick={() => inst?.clear()}>
          Clear
        </button>
      </div>
      <div className="dec-panes">
        <Fst4wList rows={rows} tx={tx?.lines ?? []} />
      </div>
      {tx && <TxStrip tx={tx} band={D.bandName(dial)} />}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------- waterfall

const LO_HZ = 1350;
const HI_HZ = 1650;
const WF_HEIGHT = 110;
const TICKS = [1400, 1450, 1500, 1550, 1600];
/** The signal's width: 4 tones, each a symbol's rate apart. */
const SIG_HZ: Record<D.Fst4wPeriod, number> = { 120: 5.9, 300: 2.2, 900: 0.7, 1800: 0.4 };
const clampTx = (hz: number) => Math.round(Math.max(TX_HZ[0], Math.min(TX_HZ[1], hz)));

/** The band's audio, the part searched marked, the Tx frequency in red. Click or drag: the Tx frequency there. */
function Fst4wWaterfall({ inst, tx, period }: { inst: Fst4wInstance | undefined; tx: Fst4wTx; period: D.Fst4wPeriod }) {
  const lines = useMemo(() => () => beaconLines(period * 1000, LO_HZ, HI_HZ), [period]);
  const { wrapRef, cvRef } = useWaterfall(inst, lines, WF_HEIGHT, useLut());
  const [hover, setHover] = useState<number | null>(null);
  const dragging = useRef(false);
  const hzAt = (clientX: number) => {
    const r = wrapRef.current!.getBoundingClientRect();
    return LO_HZ + Math.max(0, Math.min(1, (clientX - r.left) / r.width)) * (HI_HZ - LO_HZ);
  };
  const pct = (hz: number) => `${((hz - LO_HZ) / (HI_HZ - LO_HZ)) * 100}%`;
  const f = tx.s.txFreq;
  return (
    <div
      className="ftwf wsprwf"
      ref={wrapRef}
      title={`Click or drag: the Tx frequency (${TX_HZ[0]}–${TX_HZ[1]} Hz)`}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        dragging.current = true;
        e.currentTarget.setPointerCapture(e.pointerId);
        tx.set({ txFreq: clampTx(hzAt(e.clientX)) });
      }}
      onPointerMove={(e) => {
        const hz = hzAt(e.clientX);
        setHover(Math.round(hz));
        if (dragging.current) tx.set({ txFreq: clampTx(hz) });
      }}
      onPointerUp={() => (dragging.current = false)}
      onPointerCancel={() => (dragging.current = false)}
      onPointerLeave={() => setHover(null)}
    >
      <div className="ftwf-scale">
        {TICKS.map((t) => (
          <span key={t} style={{ left: pct(t) }}>
            {t}
          </span>
        ))}
        {hover !== null && (
          <span className="ftwf-hover" style={{ left: pct(hover) }}>
            {hover}
          </span>
        )}
      </div>
      <div className="ftwf-body" style={{ height: WF_HEIGHT }}>
        <canvas ref={cvRef} />
        <div className="wsprwf-band" style={{ left: pct(1400), width: `${(200 / (HI_HZ - LO_HZ)) * 100}%` }} />
        <div className="ftwf-mark ftwf-tx" style={{ left: pct(f), width: `max(2px, ${(SIG_HZ[period] / (HI_HZ - LO_HZ)) * 100}%)` }} title={`Tx ${f} Hz`} />
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------- decodes

type Row = Fst4wDecode | { tx: Fst4wTxLine };
const periodOf = (x: Row) => ('tx' in x ? x.tx.periodMs : x.periodMs);
const mhz = (hz: number) => (hz / 1e6).toFixed(6);

/** The decodes and this station's transmissions, newest period first. */
function arrange(rows: Fst4wDecode[], tx: Fst4wTxLine[]): Row[] {
  // (stable: within a period, the decodes in the decoder's order)
  return [...rows, ...tx.map((t) => ({ tx: t }))].sort((a, b) => periodOf(b) - periodOf(a));
}

function Fst4wList({ rows, tx }: { rows: Fst4wDecode[]; tx: Fst4wTxLine[] }) {
  const me = useStation().call;
  const [follow, setFollow] = useState(true);
  const listRef = useRef<HTMLDivElement>(null);
  const height = useRef(0);
  const list = useMemo(() => arrange(rows, tx), [rows, tx]);
  const top = list.length ? `${periodOf(list[0]!)}:${list.length}` : '';
  useLayoutEffect(() => {
    const el = listRef.current;
    if (!el) return;
    if (follow) el.scrollTop = 0;
    else el.scrollTop += el.scrollHeight - height.current;
    height.current = el.scrollHeight;
  }, [top, follow]);
  let band = false;
  return (
    <div className="dec-pane wide">
      <div className="dec-pane-h">Band Activity</div>
      <div
        className="dec-list"
        ref={listRef}
        onScroll={(e) => {
          const atTop = e.currentTarget.scrollTop < 24;
          if (atTop !== follow) setFollow(atTop);
        }}
      >
        <table className="dec-table wspr-table">
          <thead>
            <tr>
              <th>UTC</th>
              <th>dB</th>
              <th>DT</th>
              <th title="MHz">Freq</th>
              <th title="The period's length">Period</th>
              <th>Call</th>
              <th>Grid</th>
              <th title="The power the sender reports">dBm</th>
              <th title="Distance from this station's locator, km">km</th>
              <th title="Bearing from this station, degrees from true north">Az</th>
              <th className="dec-cty" title="The sender's country (DXCC entity, from cty.dat)">
                Country
              </th>
            </tr>
          </thead>
          <tbody>
            {list.map((x, i, all) => {
              const cycle = i > 0 && periodOf(all[i - 1]!) !== periodOf(x) ? ' dec-cycle' : '';
              if (i === 0 || cycle) band = !band;
              if ('tx' in x) {
                const t = x.tx;
                return (
                  <tr key={`tx${t.periodMs}`} className={`dec-tx${cycle}`} title="Sent by this station">
                    <td>{hhmm(t.periodMs)}</td>
                    <td className="num">Tx</td>
                    <td className="num" />
                    <td className="num">{mhz(t.hz)}</td>
                    <td colSpan={7} className="dec-msg">
                      Transmitting FST4W: {t.message} · {D.bandName(t.hz)}
                      {t.measuredW !== undefined ? ` · ${watts(t.measuredW)} measured (${nearestLevel(t.measuredW)} dBm)` : ''}
                    </td>
                  </tr>
                );
              }
              const d = x;
              const call = d.call.replace(/[<>]/g, '');
              const known = !!call && !call.includes('.');
              const e = known ? cty.lookup(call) : null;
              const fl = e ? cty.flag(e.iso2) : '';
              // (a compound call's message has no locator: the one heard from it before; a longer one refines the row's)
              const heard = known ? grids.gridOf(call) : '';
              const g = heard.length > d.grid.length && heard.startsWith(d.grid.toUpperCase()) ? heard : d.grid;
              const path = isLocator(g) ? fromStation(g) : null;
              return (
                <tr key={d.id} className={`${band ? 'dec-alt' : ''} ${me && call === me ? 'dec-mine' : ''}${cycle}`} title={d.message}>
                  <td>{hhmm(d.periodMs)}</td>
                  <td className="num">{d.snr}</td>
                  <td className="num">{d.dt.toFixed(1)}</td>
                  <td className="num">{mhz(d.dialHz + d.freq)}</td>
                  <td className="num">{minutes(d.period)}</td>
                  <td className="wspr-call">{d.call}</td>
                  <td>{d.grid}</td>
                  <td className="num">{d.dbm ?? ''}</td>
                  <td className="num">{path ? Math.round(path.km) : ''}</td>
                  <td className="num">{path ? Math.round(path.deg) % 360 : ''}</td>
                  <td className="dec-cty" title={e ? `${e.name} (${e.prefix}) · ${e.continent} · CQ ${e.cq} · ITU ${e.itu}` : undefined}>
                    {fl ? <span className="flag">{fl}</span> : null}
                    {e?.name}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {!follow && (
        <button className="btn dec-newest" onClick={() => setFollow(true)}>
          ↑ Newest
        </button>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------- transmitting

function TxStrip({ tx, band }: { tx: Fst4wTx; band: string }) {
  const connected = useSyncExternalStore(datatx.onChange, datatx.ready);
  const me = useStation();
  const s = tx.s;
  const cur = tx.cur;
  const onAir = cur?.state === 'onair';
  const long = tx.tooLong();
  const ready = connected && !long;
  const num = (v: string, lo: number, hi: number, d: number) => {
    const n = Math.round(Number(v));
    return Number.isFinite(n) ? Math.max(lo, Math.min(hi, n)) : d;
  };
  const rep = tx.reportDbm(band);
  const from = rep.from && rep.from !== 'drive' ? s.measured[rep.from] : undefined;
  const pwrText = rep.w === null ? `${rep.dbm} dBm` : `${watts(rep.w)} → ${rep.dbm} dBm${rep.from === 'drive' ? ' (from the drive)' : rep.from !== band ? ` (from ${rep.from})` : ''}`;
  const pwrTitle = from
    ? `Measured ${watts(from.w)} on ${rep.from} at ${new Date(from.at).toISOString().slice(0, 16).replace('T', ' ')} UTC, scaled by the drive since`
    : rep.w !== null
      ? `Nothing measured yet: the radio's rated ${RATED_W} W at full drive, at the drive now. Each transmission is measured; then what the band gives`
      : 'The power chosen';
  const d = tx.decision;
  const next = tx.nextMessage();
  let status: string;
  if (onAir) status = `Transmitting ${cur!.text}`;
  else if (cur) status = `Next, at ${hhmm(cur.slotMs)}: ${cur.text}`;
  else if (long) status = long;
  else if (!me.call || me.locator.length < 4) status = 'Set this station’s call and locator to transmit';
  else if (tx.auto && tx.txNext) status = `Tx enabled: transmitting in the next period (${next})`;
  else if (tx.auto && d?.tx && Date.now() < d.slotMs) status = `Tx enabled: transmitting at ${hhmm(d.slotMs)} (${next})`;
  else if (tx.auto) status = `Tx enabled: ${s.txPct}% of periods; receiving${d && !d.tx ? ` at ${hhmm(d.slotMs)}` : ''}`;
  else status = `Receiving. Enable Tx to transmit ${next} in ${s.txPct}% of periods`;
  const why = long || 'Transmitting needs the Transmit panel connected';
  return (
    <div className="ftx" role="group" aria-label="Transmit">
      <div className="ftx-row">
        <button
          className={`btn ftx-enable ${tx.auto ? 'on' : ''}`}
          aria-pressed={tx.auto}
          disabled={!ready && !tx.auto}
          title={ready ? 'Enable Tx: transmit in the periods the Tx percentage chooses (off: a transmission on the air finishes)' : why}
          onClick={() => tx.enableTx(!tx.auto)}
        >
          Enable Tx
        </button>
        <button className={`btn ftx-halt ${onAir ? 'live' : ''}`} title="Halt Tx: stop now, Enable Tx and Tx Next off" onClick={() => tx.halt()}>
          Halt Tx
        </button>
        <button
          className={`btn ${tx.txNext ? 'on' : ''}`}
          aria-pressed={tx.txNext}
          disabled={!ready && !tx.txNext}
          title={ready ? 'Tx Next: transmit in the next period, whatever the percentage (turns Enable Tx on)' : why}
          onClick={() => tx.setTxNext(!tx.txNext)}
        >
          Tx Next
        </button>
        <label className="ftx-field" title="The share of periods to transmit in, chosen at random; under 40%, never two in a row (0: only with Tx Next)">
          Tx Pct
          <input type="number" min={0} max={100} step={1} value={s.txPct} onChange={(e) => tx.set({ txPct: num(e.target.value, 0, 100, s.txPct) })} />%
        </label>
        <label className="ftx-field" title={`The signal's lowest tone, Hz above the dial (${TX_HZ[0]}–${TX_HZ[1]}: where receivers look)`}>
          Tx
          <input type="number" min={TX_HZ[0]} max={TX_HZ[1]} step={1} value={s.txFreq} onChange={(e) => tx.set({ txFreq: num(e.target.value, ...TX_HZ, s.txFreq) })} />
          Hz
        </label>
        <label className="ftx-field" title={s.autoPower ? 'The power the message reports when neither a measurement nor the drive is known (Auto)' : 'The power the message reports: set it to what the transmitter sends'}>
          Power
          <select value={s.dbm} onChange={(e) => tx.set({ dbm: Number(e.target.value) })}>
            {POWERS.map(([dbm, w]) => (
              <option key={dbm} value={dbm}>
                {dbm} dBm {w}
              </option>
            ))}
          </select>
        </label>
        <label className="dec-check" title="Report the power this band gives at the drive now, from the forward power measured through each transmission. With an amplifier after the radio, turn this off and choose the power">
          <input type="checkbox" checked={s.autoPower} onChange={(e) => tx.set({ autoPower: e.target.checked })} />
          Auto
        </label>
        <span className="wspr-pwr" title={pwrTitle}>
          {band ? `${band}: ` : ''}
          {pwrText}
        </span>
        {me.locator.length === 6 && !me.call.includes('/') && (
          <label className="dec-check" title="Off: the locator's six characters every other transmission, with no power in it; on: always its first four and the power">
            <input type="checkbox" checked={s.preferType1} onChange={(e) => tx.set({ preferType1: e.target.checked })} />
            Prefer type 1 messages
          </label>
        )}
        <label className="ftx-level" title="The data's level under the transmitter's drive, dB">
          Level
          <input type="range" min={-30} max={0} step={1} value={s.levelDb} onChange={(e) => tx.set({ levelDb: Number(e.target.value) })} />
          <span>{s.levelDb} dB</span>
        </label>
      </div>
      <div className={`ftx-status ${onAir ? 'live' : ''}`} role="status">
        <span>{status}</span>
        {tx.note && <span className="dec-err">{tx.note}</span>}
      </div>
    </div>
  );
}
