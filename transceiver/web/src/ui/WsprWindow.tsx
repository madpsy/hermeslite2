// A WSPR decoder's own window, as WSJT-X's WSPR mode: the receiver it decodes and what it should be set to, the
// band dials, the two-minute period's progress, a waterfall of the WSPR band (1350–1650 Hz) with the Tx frequency
// marked, the decodes (UTC, dB, DT, frequency, drift, call, locator, power, and the path to each sender), this
// station's own transmissions among them (with the power measured through each), and the transmitting: Enable Tx,
// Halt Tx, Tx Next, Tx Pct, the Tx frequency, the power (Auto: as measured on the band), Prefer type 1 messages, and
// Band Hopping with its schedule. The transmissions are chosen in the main window (wsprtx.ts), so they go on with
// this window closed.

import { entitle } from '../engine/windows';
import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { NO_PACE, paceText } from '../engine/pace';
import { useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as D from '../engine/decoders/spec';
import type { WsprDecode, WsprInstance, WsprState } from '../engine/decoders/wspr';
import * as wsprtx from '../engine/wsprtx';
import type { WsprTx, WsprTxLine } from '../engine/wsprtx';
import * as datatx from '../engine/datatx';
import { useStation } from '../engine/station';
import { Mode } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import { openWsprMap } from './WsprMap';
import { ReportChecks } from './ReportChecks';
import * as grids from '../engine/grids';
import * as cty from '../engine/cty';
import { FtWfLines, WSPR_LOOK } from '../engine/ftwf';
import { useLut } from './Colours';
import { useWaterfall } from './wfcanvas';
import * as wsprhop from '../engine/wsprhop';
import { fromStation, isLocator } from '../engine/maidenhead';

const NONE: WsprState = { status: 'loading', decodes: [], last: null, decoding: null, pace: NO_PACE, stamped: false };
const noSub = () => () => {};
const noGet = () => NONE;
const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16).replace(':', '');
const ROWS = 1000;

function useInstance(rx: number): WsprInstance | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.wsprInstance(rx);
}

export function WsprWindow({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'wspr' ? spec0 : undefined;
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

  const ids = Object.keys(receivers).map(Number);
  const L = r ? V.letter(ids, rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;

  const radio = useRadioName();
  useEffect(() => {
    const doc = rootRef.current?.ownerDocument;
    entitle(doc, `WSPR · ${L} ${(dial / 1e3).toFixed(1)} kHz · ${radio}`);
  }, [L, dial, radio]);

  // The transmitting (in the main window: it goes on with this window closed).
  const tx = useMemo(() => (spec ? decwin.wsprDriver(rx) : null), [rx, !!spec]);
  useSyncExternalStore(tx?.subscribe ?? noSub, tx?.getVersion ?? (() => 0));

  const rows = useMemo(() => {
    const f = filter.trim().toUpperCase();
    const out = f ? st.decodes.filter((d) => d.message.includes(f)) : st.decodes;
    return out.length > ROWS ? out.slice(out.length - ROWS) : out;
  }, [st.decodes, filter]);

  if (!spec) return <div className="decwin" ref={rootRef} />;

  const p = r?.params;
  const warn: string[] = [];
  if (p && p.mode !== Mode.USB) warn.push('not USB');
  const lo = p?.lowHz ?? 0;
  const hi = p?.highHz ?? 0;
  if (p && (lo > 1300 || hi < 1700)) warn.push(`passband ${(lo / 1000).toFixed(1)}–${(hi / 1000).toFixed(1)} kHz`);
  if (p?.nr?.enabled) warn.push('NR on');
  const onDial = D.onWsprDial(dial);
  const P = D.WSPR_PERIOD_MS;
  const slow = paceText(st.pace, 'WSPR', P, spec?.opts.depth ?? 1);
  const frac = (((now % P) + P) % P) / P;

  let status: string;
  if (st.status === 'error') status = `The decoder failed: ${st.error ?? 'unknown'}${/fetch|import|404|load/i.test(st.error ?? '') ? ' (this build has no WSPR decoder: npm run fetch-ft)' : ''}`;
  else if (st.status === 'loading') status = 'Loading the decoder…';
  else if (st.decoding !== null) status = `Decoding ${hhmm(st.decoding)}…`;
  else if (st.last) status = `${hhmm(st.last.periodMs)}: ${st.last.count} decode${st.last.count === 1 ? '' : 's'} in ${(st.last.ms / 1000).toFixed(1)} s`;
  else status = 'Waiting for the first whole period (decoded 114 s in)';

  return (
    <div className="decwin" ref={rootRef}>
      <div className="decbar" role="group" aria-label={`WSPR on ${L}`}>
        <span className="popbar-id on" title={`Decoding receiver ${L}`}>
          {L}
        </span>
        <span className="dec-freq">{(dial / 1e3).toFixed(1)} kHz</span>
        <span className="dec-mode">WSPR</span>
        <select
          aria-label="Dial"
          title="Tune to a band's WSPR dial (USB, set for the decoder)"
          value={onDial ?? ''}
          onChange={(e) => {
            const hz = Number(e.target.value);
            if (hz) decwin.tuneToDial(rx, hz);
          }}
        >
          {onDial === null && <option value="">Band…</option>}
          {D.WSPR_DIALS.map((hz) => (
            <option key={hz} value={hz}>
              {D.bandOf(hz)} {(hz / 1e6).toFixed(4).replace(/0+$/, '')}
            </option>
          ))}
        </select>
        <select
          aria-label="Depth"
          title="How hard it looks: 1 fast (two passes), 2 normal (block detection, OSD), 3 the most decodes (more candidates)"
          value={spec.opts.depth}
          onChange={(e) => decwin.update(rx, (s) => (s.kind === 'wspr' ? { ...s, opts: { ...s.opts, depth: Number(e.target.value) } } : s))}
        >
          <option value={1}>Depth 1</option>
          <option value={2}>Depth 2</option>
          <option value={3}>Depth 3</option>
        </select>
        <label className="dec-check" title="The receiver's audio uncompressed (PCM, 12 kHz, ~190 kb/s) while it decodes: Opus loses weak signals">
          <input type="checkbox" checked={spec.lossless} onChange={(e) => decwin.update(rx, (s) => ({ ...s, lossless: e.target.checked }))} />
          Lossless
        </label>
        <ReportChecks rx={rx} spec={spec} />
        <button className="btn" title="The stations heard, as a table or on a map: their own window" onClick={() => openWsprMap('decoders')}>
          Heard &amp; map
        </button>
        <button className="btn dec-stop" title={`Stop decoding ${L} (closes this window)`} onClick={() => decwin.detach(rx)}>
          Stop
        </button>
      </div>
      {warn.length > 0 && (
        <div className="dec-warn" role="status">
          <span>
            {L} is {warn.join(', ')}: WSPR wants USB, {D.SEARCH[0] / 1000}–{D.SEARCH[1] / 1000} kHz, no NR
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
        <div className="dec-prog" title={`WSPR period: ${Math.floor((frac * P) / 1000)} of ${P / 1000} s`}>
          <div style={{ width: `${frac * 100}%` }} />
        </div>
        <span className={st.status === 'error' ? 'dec-err' : ''}>{status}</span>
        {!st.stamped && st.last && <span className="dec-err" title="The server didn't time the audio: periods are cut by this browser's clock (DT may be off)">browser clock</span>}
      </div>
      {tx && <WsprWaterfall inst={inst} tx={tx} />}
      <div className="dec-tools">
        <input type="search" placeholder="Filter (call, grid…)" aria-label="Filter" value={filter} onChange={(e) => setFilter(e.target.value)} />
        <span className="dec-count">{st.decodes.length} decodes</span>
        <button className="btn" onClick={() => inst?.clear()}>
          Clear
        </button>
      </div>
      <div className="dec-panes">
        <WsprList rows={rows} tx={tx?.lines ?? []} />
      </div>
      {tx && <WsprTxStrip tx={tx} />}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------- waterfall

const LO_HZ = 1350;
const HI_HZ = 1650;
const WF_HEIGHT = 110;
const TICKS = [1400, 1450, 1500, 1550, 1600];
/** The signal's width: 4 tones 1.46 Hz apart. */
const SIG_HZ = (4 * 12000) / 8192;

/** The WSPR band of the decoder's audio (an 8192-point spectrum every half second: 1.5 Hz bins), the decoder's
 * search range shaded, the Tx frequency in red. Click or drag: the Tx frequency there (1400–1600 Hz). */
function WsprWaterfall({ inst, tx }: { inst: WsprInstance | undefined; tx: WsprTx }) {
  const lines = useMemo(() => () => new FtWfLines(D.WSPR_PERIOD_MS, 6000, { n: 8192, loHz: LO_HZ, hiHz: HI_HZ }, WSPR_LOOK), []);
  const { wrapRef, cvRef } = useWaterfall(inst, lines, WF_HEIGHT, useLut());
  const [hover, setHover] = useState<number | null>(null);
  const dragging = useRef(false);
  const hzAt = (clientX: number) => {
    const r = wrapRef.current!.getBoundingClientRect();
    return LO_HZ + Math.max(0, Math.min(1, (clientX - r.left) / r.width)) * (HI_HZ - LO_HZ);
  };
  const setTx = (hz: number) => tx.set({ txFreq: Math.round(Math.max(1400, Math.min(1600, hz))) });
  const pct = (hz: number) => `${((hz - LO_HZ) / (HI_HZ - LO_HZ)) * 100}%`;
  const f = tx.s.txFreq;
  return (
    <div
      className="ftwf wsprwf"
      ref={wrapRef}
      title="Click or drag: the Tx frequency (1400–1600 Hz)"
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        dragging.current = true;
        e.currentTarget.setPointerCapture(e.pointerId);
        setTx(hzAt(e.clientX));
      }}
      onPointerMove={(e) => {
        const hz = hzAt(e.clientX);
        setHover(Math.round(hz));
        if (dragging.current) setTx(hz);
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
        <div className="ftwf-mark ftwf-tx" style={{ left: pct(f - SIG_HZ / 2), width: `max(2px, ${(SIG_HZ / (HI_HZ - LO_HZ)) * 100}%)` }} title={`Tx ${f} Hz`} />
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------- decodes

type Row = WsprDecode | { tx: WsprTxLine };
const periodOf = (x: Row) => ('tx' in x ? x.tx.periodMs : x.periodMs);

/** The decodes and this station's transmissions, newest period first. */
function arrange(rows: WsprDecode[], tx: WsprTxLine[]): Row[] {
  const from = rows.length ? rows[0]!.periodMs : -Infinity;
  const all: Row[] = [...rows, ...tx.filter((t) => t.periodMs >= from).map((t) => ({ tx: t }))];
  // (stable: within a period, the decodes in their order, best first, as wsprd gives them)
  all.sort((a, b) => periodOf(b) - periodOf(a));
  return all;
}

function WsprList({ rows, tx }: { rows: WsprDecode[]; tx: WsprTxLine[] }) {
  const me = useStation().call;
  const [follow, setFollow] = useState(true);
  const listRef = useRef<HTMLDivElement>(null);
  const height = useRef(0);
  const list = useMemo(() => arrange(rows, tx), [rows, tx, tx.length]);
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
              <th title="Hz over the transmission">Drift</th>
              <th>Call</th>
              <th>Grid</th>
              <th title="The power the sender reports">dBm</th>
              <th title="Distance from this station's locator, km">km</th>
              <th title="Bearing from this station, degrees from true north">Az</th>
              <th className="dec-cty" title="The sender's country (DXCC entity, from cty.dat)">Country</th>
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
                    <td className="num">{t.freqMhz.toFixed(6)}</td>
                    <td colSpan={7} className="dec-msg">
                      Transmitting WSPR: {t.message} · {D.bandOf(t.freqMhz * 1e6)}
                      {t.measuredW !== undefined ? ` · ${wsprtx.watts(t.measuredW)} measured (${wsprtx.nearestLevel(t.measuredW)} dBm)` : ''}
                    </td>
                  </tr>
                );
              }
              const d = x;
              const call = d.call.replace(/[<>]/g, '');
              const known = !!call && !call.includes('.');
              const e = known ? cty.lookup(call) : null;
              const fl = e ? cty.flag(e.iso2) : '';
              // (the row's own locator: a type 3 with its call's hash not known yet still has one; a longer one heard
              // from the same call refines it)
              const heard = known ? grids.gridOf(call) : '';
              const g = heard.length > d.grid.length && heard.startsWith(d.grid.toUpperCase()) ? heard : d.grid;
              const path = isLocator(g) ? fromStation(g) : null;
              const mine = !!me && call === me;
              return (
                <tr key={d.id} className={`${band ? 'dec-alt' : ''} ${mine ? 'dec-mine' : ''}${cycle}`} title={d.message}>
                  <td>{hhmm(d.periodMs)}</td>
                  <td className="num">{d.snr}</td>
                  <td className="num">{d.dt.toFixed(1)}</td>
                  <td className="num">{d.freqMhz.toFixed(6)}</td>
                  <td className="num">{d.drift}</td>
                  <td className="wspr-call">{d.call}</td>
                  <td>{d.grid}</td>
                  <td className="num">{d.dbm}</td>
                  <td className="num">{path ? Math.round(path.km) : ''}</td>
                  <td className="num">{path ? Math.round(path.deg) % 360 : ''}</td>
                  <td className="dec-cty" title={e ? `${e.name} (${e.prefix}) · ${e.continent} · CQ ${e.cq} · ITU ${e.itu}` : undefined}>
                    {e ? (
                      <>
                        {fl ? <span className="flag">{fl}</span> : null}
                        {e.name}
                      </>
                    ) : (
                      ''
                    )}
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

function WsprTxStrip({ tx }: { tx: WsprTx }) {
  const ready = useSyncExternalStore(datatx.onChange, datatx.ready);
  const me = useStation();
  const s = tx.s;
  const cur = tx.cur;
  const onAir = cur?.state === 'onair';
  const num = (v: string, lo: number, hi: number, d: number) => {
    const n = Math.round(Number(v));
    return Number.isFinite(n) ? Math.max(lo, Math.min(hi, n)) : d;
  };
  const [sched, setSched] = useState(false);
  const band = D.bandOf(vfo.rxHz(useStore.getState().receivers[tx.rx]?.params)) || '?';
  const rep = tx.reportDbm(band);
  const measuredHere = s.measured[band];
  const est = tx.estimate(band);
  const at = (ms: number) => new Date(ms).toISOString().slice(0, 16).replace('T', ' ');
  const src = est ? (s.measured[est.from] ?? null) : null;
  const pwrText = !s.autoPower
    ? measuredHere
      ? `${wsprtx.watts(measuredHere.w)} measured (${wsprtx.nearestLevel(measuredHere.w)} dBm)`
      : 'not measured yet'
    : rep.w !== null
      ? `${rep.from === band && Math.abs(rep.w - (measuredHere?.w ?? NaN)) < 0.005 ? '' : '≈'}${wsprtx.watts(rep.w)} → ${rep.dbm} dBm${rep.from === 'drive' ? ' (from the drive)' : rep.from !== band ? ` (from ${rep.from})` : ''}`
      : `not measured yet: ${s.dbm} dBm`;
  const pwrTitle =
    est && src
      ? `Measured ${wsprtx.watts(src.w)} on ${est.from} at ${at(src.at)} UTC${src.db !== undefined && Number.isFinite(tx.driveNow()) ? `, drive ${src.db.toFixed(1)} dB; now ${tx.driveNow().toFixed(1)} dB` : ''}`
      : est
        ? `Nothing measured yet: the radio's rated ${wsprtx.RATED_W} W at full drive, at the drive now (${tx.driveNow().toFixed(1)} dB). Each transmission is measured; then what the band gives`
        : 'Each transmission is measured; Auto then reports what this band gives at the drive now';
  const d = tx.decision;
  const nextAt = d ? hhmm(d.slotMs) : '';
  let status: string;
  if (tx.tuning) status = 'Tuning up before the transmission';
  else if (onAir) status = `Transmitting ${cur!.text}`;
  else if (cur) status = `Next, at ${hhmm(cur.slotMs)}: ${cur.text}`;
  else if (!me.call || me.locator.length < 4) status = 'Set this station’s call and locator to transmit';
  else if (tx.auto && tx.txNext) status = `Tx enabled: transmitting in the next period (${tx.nextMessage()})`;
  else if (tx.auto && d && d.tx && Date.now() < d.slotMs) status = `Tx enabled: transmitting at ${nextAt} (${tx.nextMessage()})`;
  else if (tx.auto) status = `Tx enabled: ${s.txPct}% of periods; receiving${d && !d.tx ? ` at ${nextAt}` : ''}`;
  else status = `Receiving. Enable Tx to transmit ${tx.nextMessage()} in ${s.txPct}% of periods`;
  return (
    <div className="ftx" role="group" aria-label="Transmit">
      <div className="ftx-row">
        <button
          className={`btn ftx-enable ${tx.auto ? 'on' : ''}`}
          aria-pressed={tx.auto}
          disabled={!ready && !tx.auto}
          title={ready ? 'Enable Tx: transmit in the periods the Tx percentage chooses (off: a transmission on the air finishes)' : 'Transmitting needs the Transmit panel connected'}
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
          title="Tx Next: transmit in the next period, whatever the percentage (turns Enable Tx on)"
          onClick={() => tx.setTxNext(!tx.txNext)}
        >
          Tx Next
        </button>
        <label className="ftx-field" title="The share of periods to transmit in, chosen at random in each two-hour block (0: only with Tx Next)">
          Tx Pct
          <input type="number" min={0} max={100} step={1} value={s.txPct} onChange={(e) => tx.set({ txPct: num(e.target.value, 0, 100, s.txPct) })} />%
        </label>
        <label className="ftx-field" title="The middle of the signal, Hz above the dial (1400–1600: the WSPR band)">
          Tx
          <input type="number" min={1400} max={1600} step={1} value={s.txFreq} onChange={(e) => tx.set({ txFreq: num(e.target.value, 1400, 1600, s.txFreq) })} />
          Hz
        </label>
        <label className="ftx-field" title={s.autoPower ? 'The power the message reports until this band has a measurement (Auto then reports what was measured)' : 'The power the message reports: set it to what the transmitter sends'}>
          Power
          <select value={s.dbm} onChange={(e) => tx.set({ dbm: Number(e.target.value) })}>
            {wsprtx.POWERS.map(([dbm, w]) => (
              <option key={dbm} value={dbm}>
                {dbm} dBm {w}
              </option>
            ))}
          </select>
        </label>
        <label
          className="dec-check"
          title="Report the power this band gives at the drive now (the nearest WSPR level), from the forward power measured through each transmission (the message is fixed before one starts, so it's the last one's). With an amplifier after the radio, turn this off and choose the power"
        >
          <input type="checkbox" checked={s.autoPower} onChange={(e) => tx.set({ autoPower: e.target.checked })} />
          Auto
        </label>
        <span className="wspr-pwr" title={pwrTitle}>
          {band}: {pwrText}
        </span>
        <label className="dec-check" title="A compound call or 6-character locator: send type 1 messages where it can (the locator's first four), rather than types 2 and 3 in turn">
          <input type="checkbox" checked={s.preferType1} onChange={(e) => tx.set({ preferType1: e.target.checked })} />
          Prefer type 1 messages
        </label>
        <label className="ftx-level" title="The data's level under the transmitter's drive, dB">
          Level
          <input type="range" min={-30} max={0} step={1} value={s.levelDb} onChange={(e) => tx.set({ levelDb: Number(e.target.value) })} />
          <span>{s.levelDb} dB</span>
        </label>
      </div>
      <div className="ftx-row">
        <label className="dec-check" title="Band Hopping: at the end of each period, go to the band the coordinated schedule has for the next one (each band in turn, every 20 minutes), if it's one of this time of day's in the schedule; else another of them">
          <input type="checkbox" checked={s.hopping} onChange={(e) => tx.set({ hopping: e.target.checked })} />
          Band Hopping
        </label>
        <button className={`btn ${sched ? 'on' : ''}`} aria-expanded={sched} title="The bands for each time of day, the tune-ups and the receive-only bands" onClick={() => setSched(!sched)}>
          Schedule
        </button>
        {s.hopping && (
          <span className="wspr-hop" title="The time of day here (from this station's locator) and the band chosen for the next period">
            {tx.hop ? `${tx.hop.period}${tx.hop.band ? ` · ${tx.hop.band}` : ': none of its bands ticked'}` : `${wsprhop.PERIODS[wsprhop.grayline(Date.now(), me.locator.slice(0, 6), s.grayMin)]}: hops at the end of this period`}
            {tx.tuning ? ' · tuning up' : ''}
          </span>
        )}
      </div>
      {sched && <HopSchedule tx={tx} />}
      <div className={`ftx-status ${onAir ? 'live' : ''}`} role="status">
        <span>{status}</span>
        {tx.note && <span className="dec-err">{tx.note}</span>}
      </div>
    </div>
  );
}

/** WSJT-X's band hopping schedule: a tick for each band in each time of day, and the Tune and Rx only rows; the
 * coordinated bands' columns (all ten here). Gray time: the grayline's width. */
function HopSchedule({ tx }: { tx: WsprTx }) {
  const s = tx.s;
  const toggle = (r: number, b: number) => tx.set({ hopTable: s.hopTable.map((row, i) => (i === r ? row.map((v, j) => (j === b ? !v : v)) : row)) });
  return (
    <div className="wspr-sched" role="group" aria-label="Band hopping schedule">
      <table>
        <thead>
          <tr>
            <th />
            {wsprhop.BANDS.map((b) => (
              <th key={b}>{b.replace(' ', '')}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {wsprhop.PERIODS.map((p, r) => (
            <tr key={p}>
              <th>{p}</th>
              {wsprhop.BANDS.map((b, j) => (
                <td key={b}>
                  <input type="checkbox" aria-label={`${p}: ${b}`} checked={s.hopTable[r]![j]!} onChange={() => toggle(r, j)} />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      <label className="ftx-field" title="The sunrise and sunset grayline periods' width (around the sun's rising and setting at this station's locator)">
        Gray time
        <input type="number" min={1} max={120} step={1} value={s.grayMin} onChange={(e) => tx.set({ grayMin: Math.max(1, Math.min(120, Math.round(Number(e.target.value)) || 60)) })} />
        min
      </label>
    </div>
  );
}
