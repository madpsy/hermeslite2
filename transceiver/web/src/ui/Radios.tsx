import { useEffect, useState } from 'react';
import { TopClock } from './Clock';
import { CountryFile } from './CountryFile';
import { Lookups } from './Qrz';
import { BackupRestore } from './Backup';
import { Gateware, STANDING } from './Gateware';
import { MacAddress } from './MacAddress';
import { isShipped } from '../engine/radiomac';
import * as FW from '../engine/firmware';
import { StationChip } from './Station';
import { notify, useStore } from '../store';
import { offRadio } from '../engine/panes';
import { SourceMark } from './SourceLogo';
import * as H from '../engine/hl2rx';
import * as hl2ctl from './hl2ctl';
import { SET_PASSWORD } from './access';
import { Invite } from './Invite';
import { PasswordField } from './PasswordField';
import { passwordProblem } from '../engine/password';
import * as cal from '../engine/calib';
import * as vfo from '../engine/vfo';
import * as oc from '../engine/oc';
import * as XV from '../engine/xvtr';
import * as txctl from './txctl';
import * as steal from '../engine/steal';
import { Availability, type RadioInfo, type TxLimits } from '../wire/gen/control_pb';
import * as atu from '../engine/atu';
import * as AMP from '../engine/amp';
import { useTxNow } from '../engine/smeter';

const mac = (m: Uint8Array) => Array.from(m, (b) => b.toString(16).padStart(2, '0')).join(':');

function availabilityText(r: RadioInfo): { text: string; tone: '' | 'warn' | 'dim' } {
  switch (r.availability) {
    case Availability.AVAILABLE:
      return { text: 'Available', tone: '' };
    case Availability.IN_USE:
      if (r.engineReason === 'starting') return { text: 'Starting…', tone: 'dim' };
      return r.holder?.you ? { text: 'In use by you', tone: '' } : { text: `In use by ${r.holder?.user ?? 'another user'}`, tone: 'dim' };
    case Availability.BUSY_ELSEWHERE:
      return { text: 'Streaming to another program', tone: 'warn' };
    case Availability.OFFLINE:
      return { text: 'Not answering', tone: 'dim' };
    case Availability.UNSUITABLE:
      return { text: r.engineReason || 'Unsuitable', tone: 'warn' };
    default:
      return { text: '', tone: 'dim' };
  }
}

/** The clock reference: CL1's input and CL2's output, and which radios share a clock through them. */
function Clock({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const radios = useStore((s) => s.radios);
  const set = (clockIn: string, clockOut: string) => send({ case: 'radioClockSet', value: { radioId: r.radioId, clockIn, clockOut } } as never);
  const cin = r.clockIn || 'crystal';
  const cout = r.clockOut || 'off';
  const feeds = cout === '76.8m' ? radios.filter((x) => x.radioId !== r.radioId && x.clockIn === '76.8m') : [];
  const from = cin === '76.8m' ? radios.filter((x) => x.radioId !== r.radioId && x.clockOut === '76.8m') : [];
  return (
    <span className="radio-clock">
      <label title="The ADC clock's reference. External only with one connected: the server checks it and falls back to the crystal if it doesn't lock">
        CL1
        <select value={cin} onChange={(e) => set(e.target.value, cout)} aria-label="CL1 input">
          <option value="crystal">crystal</option>
          <option value="10m">10 MHz in</option>
          <option value="76.8m">76.8 MHz in (another HL2)</option>
        </select>
      </label>
      <label title="CL2's output: 76.8 MHz for another HL2's CL1 (the two then share one clock), or 10 MHz for other equipment">
        CL2
        <select value={cout} onChange={(e) => set(cin, e.target.value)} aria-label="CL2 output">
          <option value="off">off</option>
          <option value="76.8m">76.8 MHz out</option>
          <option value="10m">10 MHz out</option>
        </select>
      </label>
      {feeds.length > 0 && <span className="dim">→ {feeds.map((x) => x.name).join(', ')}</span>}
      {from.length > 0 && <span className="dim">← {from.map((x) => x.name).join(', ')}</span>}
    </span>
  );
}

/** Receive only: never transmit through this radio (no antenna, a receive-only site, …). Kept on the server and
 * applied at once: anything on the air stops. Marking is one click; clearing (transmitting allowed again) takes two. */
/** The radio's name, renamed in place: kept on the server, shown to every page. Empty: the default ("HL2" and the
 * end of its MAC). */
function RadioName({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const [edit, setEdit] = useState<string | null>(null);
  const save = () => {
    if (edit !== null && edit.trim() !== r.name) send({ case: 'radioNameSet', value: { radioId: r.radioId, name: edit.trim() } } as never);
    setEdit(null);
  };
  if (edit === null)
    return (
      <span className="radio-name">
        {r.name}{' '}
        <button className="btn radio-rename" title="Rename this radio (kept on the server; every page sees it). Clear it for the default name" onClick={() => setEdit(r.name)}>
          Rename
        </button>
      </span>
    );
  return (
    <span className="radio-name">
      <input
        autoFocus
        value={edit}
        maxLength={40}
        placeholder={`HL2 ${mac(r.mac).slice(9)}`}
        aria-label="Radio name"
        onChange={(e) => setEdit(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') save();
          if (e.key === 'Escape') setEdit(null);
        }}
      />{' '}
      <button className="btn radio-rename" onClick={save}>
        Save
      </button>{' '}
      <button className="btn radio-rename" onClick={() => setEdit(null)}>
        Cancel
      </button>
    </span>
  );
}

/** The radio's antenna, free text (optional): kept on the server with the radio, sent with its spots to PSK Reporter
 *  and shown in the top bar. */
function RadioAntenna({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const [edit, setEdit] = useState<string | null>(null);
  const save = () => {
    if (edit !== null && edit.trim() !== (r.antenna ?? '')) send({ case: 'radioAntennaSet', value: { radioId: r.radioId, antenna: edit.trim() } } as never);
    setEdit(null);
  };
  if (edit === null)
    return (
      <span className="radio-clock">
        <span title="Sent with this radio's spots to PSK Reporter, and shown in the top bar">Antenna</span>
        <span className={r.antenna ? 'radio-antenna' : 'dim'}>{r.antenna || 'not set'}</span>
        <button className="btn radio-rename" title="This radio's antenna (kept on the server; optional). Clear it for none" onClick={() => setEdit(r.antenna ?? '')}>
          Edit
        </button>
      </span>
    );
  return (
    <span className="radio-clock">
      <span>Antenna</span>
      <input
        autoFocus
        className="radio-antenna-in"
        value={edit}
        maxLength={100}
        placeholder="e.g. EFHW 40-10 m at 8 m"
        aria-label="Antenna"
        onChange={(e) => setEdit(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') save();
          if (e.key === 'Escape') setEdit(null);
        }}
      />
      <button className="btn radio-rename" onClick={save}>
        Save
      </button>
      <button className="btn radio-rename" onClick={() => setEdit(null)}>
        Cancel
      </button>
    </span>
  );
}

function ReceiveOnly({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const [asking, setAsking] = useState(false);
  useEffect(() => {
    if (!asking) return;
    const t = window.setTimeout(() => setAsking(false), 5000);
    return () => window.clearTimeout(t);
  }, [asking]);
  const put = (on: boolean) => send({ case: 'radioReceiveOnlySet', value: { radioId: r.radioId, on } } as never);
  return (
    <span className="radio-clock">
      <label title="Never transmit through this radio: PTT, tune, CW and the test signals are refused, from every page and program. Kept on the server; applies at once (anything on the air stops)">
        <input
          type="checkbox"
          checked={r.receiveOnly}
          aria-label="Receive only"
          onChange={(e) => {
            if (e.target.checked) return put(true);
            if (!asking) return setAsking(true);
            setAsking(false);
            put(false);
          }}
        />
        Receive only
      </label>
      {asking && <span className="warn">Click again to allow transmitting through this radio</span>}
    </span>
  );
}

/** Calibration, for the radio in use: the frequency (ppb) against a standard-frequency station's carrier, and the
 * S-meter's trim against a signal generator; either typed, or measured over a few seconds on the selected receiver. */
function Calibrate({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const sel = useStore((s) => s.selectedRx);
  const receivers = useStore((s) => s.receivers);
  const [ppb, setPpb] = useState(String(Math.round(r.freqPpb ?? 0)));
  const [trim, setTrim] = useState(String(+(r.levelTrimDb ?? 0).toFixed(1)));
  const [gen, setGen] = useState('-73');
  const [run, setRun] = useState<{ kind: 'freq' | 'level'; left: number; result?: string; apply?: () => void } | null>(null);
  useEffect(() => setPpb(String(Math.round(r.freqPpb ?? 0))), [r.freqPpb]);
  useEffect(() => setTrim(String(+(r.levelTrimDb ?? 0).toFixed(1))), [r.levelTrimDb]);
  const put = (p: number, t: number) => send({ case: 'radioCalibrationSet', value: { radioId: r.radioId, freqPpb: p, levelTrimDb: t } } as never);
  const rx = sel !== null ? receivers[sel] : undefined;
  const at = rx ? vfo.rxHz(rx.params) : 0;
  const std = at ? cal.nearestStandard(at) : null;
  // Sample for `secs`: the carrier's frequency, or the signal level, on the selected receiver.
  const measure = (kind: 'freq' | 'level', secs: number) => {
    if (sel === null) return notify('Select a receiver first');
    const sm = new cal.Sampler();
    const t0 = performance.now();
    const iv = setInterval(() => {
      const st = useStore.getState();
      sm.add(kind === 'freq' ? (st.carrier[sel]?.hz ?? NaN) : (st.signal[sel] ?? NaN));
      const left = Math.max(0, secs - (performance.now() - t0) / 1000);
      if (left > 0) return setRun({ kind, left });
      clearInterval(iv);
      const p0 = r.freqPpb ?? 0;
      const t0db = r.levelTrimDb ?? 0;
      if (kind === 'freq') {
        if (!std) return setRun({ kind, left: 0, result: 'Not on a standard frequency' });
        if (sm.count < secs * 5) return setRun({ kind, left: 0, result: 'No steady carrier: tune it in CW (or USB) with the carrier in the passband' });
        const m = sm.median();
        const next = cal.ppbFrom(p0, m, std.hz);
        setRun({
          kind,
          left: 0,
          result: `${std.names.join(', ')} ${(std.hz / 1e6).toFixed(3)} MHz read ${(m - std.hz).toFixed(2)} Hz off (±${sm.spread().toFixed(2)}): ${Math.round(next)} ppb`,
          apply: () => put(Math.round(next), t0db),
        });
      } else {
        const g = parseFloat(gen);
        if (!Number.isFinite(g)) return setRun({ kind, left: 0, result: "Type the generator's level (dBm) first" });
        if (sm.count < secs * 5) return setRun({ kind, left: 0, result: 'No reading: is the receiver on the generator?' });
        const m = sm.median();
        const next = cal.trimFrom(t0db, m, g);
        setRun({
          kind,
          left: 0,
          result: `Read ${m.toFixed(1)} dBm (±${sm.spread().toFixed(1)}) for ${g} dBm: trim ${next >= 0 ? '+' : ''}${next.toFixed(1)} dB`,
          apply: () => put(p0, +next.toFixed(1)),
        });
      }
    }, 200);
    setRun({ kind, left: secs });
  };
  return (
    <div className="calib">
      <div className="calib-row">
        <span className="st-l">Frequency</span>
        <input value={ppb} inputMode="numeric" aria-label="Frequency calibration, ppb" onChange={(e) => setPpb(e.target.value)} />
        <span className="dim">ppb</span>
        <button className="btn" onClick={() => Number.isFinite(+ppb) && put(+ppb, r.levelTrimDb ?? 0)}>
          Set
        </button>
        <button
          className="btn"
          disabled={!!run && run.left > 0}
          title="Tune a standard-frequency station (WWV, CHU, RWM, BPM) in CW or USB with its carrier in the passband, then measure for 10 s"
          onClick={() => measure('freq', 10)}
        >
          Measure{std ? ` on ${std.names[0]} ${(std.hz / 1e6).toFixed(3)}` : ''}
        </button>
      </div>
      <div className="calib-row">
        <span className="st-l">S-meter</span>
        <input value={trim} inputMode="decimal" aria-label="S-meter trim, dB" onChange={(e) => setTrim(e.target.value)} />
        <span className="dim">dB</span>
        <button className="btn" onClick={() => Number.isFinite(+trim) && put(r.freqPpb ?? 0, +trim)}>
          Set
        </button>
        <span className="dim">generator</span>
        <input value={gen} inputMode="decimal" aria-label="Signal generator level, dBm" onChange={(e) => setGen(e.target.value)} />
        <span className="dim">dBm</span>
        <button className="btn" disabled={!!run && run.left > 0} title="Feed the generator into the antenna input, tune it, and measure for 5 s" onClick={() => measure('level', 5)}>
          Measure
        </button>
      </div>
      {run && (
        <div className="calib-row" role="status">
          <span>{run.left > 0 ? `Measuring… ${run.left.toFixed(0)} s` : run.result}</span>
          {run.apply && (
            <button
              className="btn primary"
              onClick={() => {
                run.apply!();
                setRun(null);
              }}
            >
              Apply
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** The OC pins: the filter board, its receive filters, and a band's own pins (an amplifier's or antenna switch's
 * band lines) in place of those worked out. */
function OcPins({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const now = useStore((s) => s.ocNow);
  const board = r.filterBoard || 'none';
  const rxFilter = r.ocRxFilter || 'manual';
  const list: oc.BandSetting[] = (r.ocBands ?? []).map((b) => ({ band: b.band, rx: b.rx, tx: b.tx, antRx: b.antRx, antTx: b.antTx }));
  const io = now?.io ?? null;
  const put = (b: string, f: string, bands: oc.BandSetting[]) =>
    send({ case: 'radioOcSet', value: { radioId: r.radioId, filterBoard: b, rxFilter: f, rxHpf: r.ocRxHpf, rxLpf: r.ocRxLpf, bands, transverters: r.transverters ?? [] } } as never);
  // (the board's pins are its filters': a band's own setting changes only the others)
  const fixed = oc.boardPins(board);
  const manual = (r.ocRxHpf ? oc.N2ADR_HPF : 0) | (r.ocRxLpf ?? 0);
  const pins = (band: string, which: 'rx' | 'tx', own: number, auto: number | null) => {
    const code = ((auto ?? 0) & fixed) | ((own >= 0 ? own : (auto ?? 0)) & ~fixed);
    return (
      <span className={`oc-pins ${own >= 0 ? 'own' : ''}`} role="group" aria-label={`${band} ${which === 'rx' ? 'receive' : 'transmit'} pins`}>
        {[1, 2, 3, 4, 5, 6, 7].map((n) => {
          const on = !!(code & (1 << (n - 1)));
          const ofBoard = !!(fixed & (1 << (n - 1)));
          return (
            <button
              key={n}
              className={`oc-pin ${on ? 'on' : ''}`}
              aria-pressed={on}
              disabled={ofBoard}
              title={`Pin ${n} ${on ? 'on' : 'off'}${ofBoard ? ' (the filter board’s: its filters, for transmit always the band’s low-pass)' : own >= 0 ? ' (set for this band)' : ' (as worked out)'}`}
              onClick={() => {
                put(board, rxFilter, oc.withBand(list, band, { [which]: code ^ (1 << (n - 1)) }));
              }}
            >
              {n}
            </button>
          );
        })}
      </span>
    );
  };
  return (
    <div className="calib oc">
      <div className="calib-row">
        <span className="st-l">Filter board</span>
        <select value={board} aria-label="Filter board" onChange={(e) => put(e.target.value, rxFilter, list)}>
          <option value="none">none</option>
          <option value="n2adr">N2ADR (low-pass per band, receive high-pass)</option>
        </select>
        {board === 'n2adr' && <span className="dim">receive filters: in the RX filters panel</span>}
      </div>
      {now && (
        <div className="calib-row dim" role="status">
          Now: receive pins {oc.pinsText(now.rx)} · transmit pins {oc.pinsText(now.tx)}
        </div>
      )}
      <div className="calib-row dim" role="status">
        {io
          ? `I/O board: version ${io.version}, firmware ${io.firmware} · inputs ${io.inputs.toString(2).padStart(8, '0')}${io.fault ? ` · FAULT ${io.fault}` : ''} · it gets the TX frequency and each band's antennas`
          : 'No I/O board found (it would get the TX frequency and antennas per band)'}
      </div>
      <div className="oc-grid" role="table" aria-label="OC pins by band">
        <div className="oc-head" role="row">
          <span role="columnheader">Band</span>
          <span role="columnheader">Receive 1–7</span>
          <span role="columnheader">Transmit 1–7</span>
          {io && <span role="columnheader">Antenna RX / TX</span>}
          <span />
        </div>
        {[...oc.BANDS.map((b) => b[0]), oc.GENERAL].map((band) => {
          const own = list.find((b) => b.band === band) ?? { band, rx: -1, tx: -1, antRx: 0, antTx: 0 };
          const auto = oc.workedOut(board, rxFilter, band, manual);
          return (
            <div className="oc-row" role="row" key={band}>
              <span className="oc-band" role="cell">
                {band === oc.GENERAL ? 'other' : band}
              </span>
              <span role="cell">{pins(band, 'rx', own.rx, auto.rx)}</span>
              <span role="cell">{auto.tx === null && own.tx < 0 ? <span className="dim oc-none">no TX filter</span> : pins(band, 'tx', own.tx, auto.tx)}</span>
              {io && (
                <span role="cell" className="oc-ants">
                  {(['antRx', 'antTx'] as const).map((k) => (
                    <select
                      key={k}
                      value={own[k] || 1}
                      aria-label={`${band} ${k === 'antRx' ? 'receive' : 'transmit'} antenna`}
                      onChange={(e) => put(board, rxFilter, oc.withBand(list, band, { [k]: +e.target.value === 1 ? 0 : +e.target.value }))}
                    >
                      {[1, 2, 3].map((a) => (
                        <option key={a} value={a}>
                          {a}
                        </option>
                      ))}
                    </select>
                  ))}
                </span>
              )}
              <span role="cell">
                {(own.rx >= 0 || own.tx >= 0 || own.antRx > 0 || own.antTx > 0) && (
                  <button
                    className="btn oc-reset"
                    title="Back to the worked-out pins"
                    aria-label={`${band}: back to the worked-out pins`}
                    onClick={() => put(board, rxFilter, oc.withBand(list, band, { rx: -1, tx: -1, antRx: 0, antTx: 0 }))}
                  >
                    ↺
                  </button>
                )}
              </span>
            </div>
          );
        })}
      </div>
      <div className="calib-row dim">
        {fixed
          ? 'The filter board drives these pins (greyed): for receive, as the RX filters panel sets; for transmit, always the band’s own low-pass, and nothing set here or for a transverter changes it. Transmit is refused where the board has no low-pass.'
          : 'Bright pins are set for that band; dim ones are as worked out.'}
      </div>
    </div>
  );
}

/** Transverters: each an IF window on the HL2 standing for an RF band, with its own pins, drive ceiling and PA
 * choice; chosen on the band row. Edited here, kept by the server with the radio. */
function Transverters({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const saved: XV.Xvtr[] = (r.transverters ?? []).map((x) => ({ ...x }));
  const [list, setList] = useState<XV.Xvtr[]>(saved);
  const savedKey = JSON.stringify(saved);
  useEffect(() => setList(JSON.parse(savedKey)), [savedKey]);
  const dirty = JSON.stringify(list) !== savedKey;
  const problems = list.map((_, i) => XV.problem(list, i));
  const save = () =>
    send({
      case: 'radioOcSet',
      value: {
        radioId: r.radioId,
        filterBoard: r.filterBoard || 'none',
        rxFilter: r.ocRxFilter || 'manual',
        rxHpf: r.ocRxHpf,
        rxLpf: r.ocRxLpf,
        bands: r.ocBands ?? [],
        transverters: list.map((x) => ({ ...x, name: x.name.trim() })),
      },
    } as never);
  const upd = (i: number, change: Partial<XV.Xvtr>) => setList(list.map((x, j) => (j === i ? { ...x, ...change } : x)));
  const mhz = (i: number, k: 'rfHz' | 'ifHz' | 'widthHz', label: string) => (
    <label className="xv-field">
      <span className="st-l">{label}</span>
      <input
        inputMode="decimal"
        defaultValue={(list[i]![k] / 1e6).toString()}
        key={`${k}${list[i]![k]}`}
        aria-label={`${list[i]!.name} ${label}, MHz`}
        onBlur={(e) => {
          const v = parseFloat(e.target.value);
          if (Number.isFinite(v)) upd(i, { [k]: Math.round(v * 1e6) });
        }}
      />
      <span className="dim">MHz</span>
    </label>
  );
  const pins = (i: number, k: 'rxOc' | 'txOc', label: string) => (
    <span className="xv-field">
      <span className="st-l">{label}</span>
      <span className="oc-pins own" role="group" aria-label={`${list[i]!.name} ${label} pins`}>
        {[1, 2, 3, 4, 5, 6, 7].map((n) => {
          const on = !!(list[i]![k] & (1 << (n - 1)));
          return (
            <button key={n} className={`oc-pin ${on ? 'on' : ''}`} aria-pressed={on} onClick={() => upd(i, { [k]: list[i]![k] ^ (1 << (n - 1)) })}>
              {n}
            </button>
          );
        })}
      </span>
    </span>
  );
  return (
    <div className="calib xv">
      {list.length === 0 && <div className="calib-row dim">None. A transverter takes the HL2's output on an IF (say 28 MHz) to another band (say 144 MHz).</div>}
      {list.map((x, i) => (
        <div className="xv-row" key={i}>
          <div className="calib-row">
            <label className="xv-field">
              <span className="st-l">Name</span>
              <input value={x.name} maxLength={16} aria-label="Transverter name" onChange={(e) => upd(i, { name: e.target.value })} />
            </label>
            {mhz(i, 'rfHz', 'RF')}
            {mhz(i, 'ifHz', 'IF')}
            {mhz(i, 'widthHz', 'Width')}
            <button className="btn" aria-label={`Delete ${x.name}`} onClick={() => setList(list.filter((_, j) => j !== i))}>
              ✕
            </button>
          </div>
          <div className="calib-row">
            {pins(i, 'rxOc', 'RX pins')}
            {pins(i, 'txOc', 'TX pins')}
            <label className="xv-field" title="The radio's 4-bit drive is held at or under this while the transverter is in use">
              <span className="st-l">Drive ≤</span>
              <select value={x.maxDrive} aria-label={`${x.name} drive ceiling`} onChange={(e) => upd(i, { maxDrive: +e.target.value })}>
                {Array.from({ length: 16 }, (_, d) => (
                  <option key={d} value={d}>
                    {d}
                  </option>
                ))}
              </select>
            </label>
            <label className="xv-field" title="Through the HL2's PA (most transverters take the low-level output: off)">
              <input type="checkbox" checked={x.pa} onChange={(e) => upd(i, { pa: e.target.checked })} />
              <span>PA</span>
            </label>
          </div>
          {problems[i] && <div className="calib-row warn-text">{problems[i]}</div>}
          <div className="calib-row dim">
            {(x.rfHz / 1e6).toFixed(3)}–{((x.rfHz + x.widthHz) / 1e6).toFixed(3)} MHz shown for {(x.ifHz / 1e6).toFixed(3)}–{((x.ifHz + x.widthHz) / 1e6).toFixed(3)} MHz
          </div>
        </div>
      ))}
      <div className="calib-row">
        <button className="btn" disabled={list.length >= 8} onClick={() => setList([...list, XV.fresh(list)])}>
          Add transverter
        </button>
        <button className="btn primary" disabled={!dirty || problems.some((p) => p)} onClick={save}>
          Save
        </button>
        {dirty && (
          <button className="btn" onClick={() => setList(JSON.parse(savedKey))}>
            Undo
          </button>
        )}
      </div>
    </div>
  );
}

/** Power calibration per band: the meter against a wattmeter (measured while tuning: type what the wattmeter
 * reads), and a drive trim to even the bands out. */
function PowerCal({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const txState = useStore((s) => s.tx);
  const saved = new Map((r.powerCal ?? []).map((c) => [c.band, { meter: c.meterDb, drive: c.driveDb }]));
  const [meter, setMeter] = useState('');
  const [note, setNote] = useState('');
  const put = (band: string, c: { meter: number; drive: number }) => {
    const next = new Map(saved);
    next.set(band, c);
    send({
      case: 'radioPowerCalSet',
      value: { radioId: r.radioId, bands: [...next].filter(([, v]) => v.meter || v.drive).map(([band, v]) => ({ band, meterDb: v.meter, driveDb: v.drive })) },
    } as never);
  };
  const band = txState ? oc.bandName(txState.freq) : null;
  const measure = () => {
    const w = parseFloat(meter);
    const shown = txctl.get()?.powerW() ?? NaN;
    if (!band || !txState?.keyed) return setNote('Tune (or transmit a carrier) on the band first');
    if (!(w > 0) || !(shown > 0.05)) return setNote('Type the wattmeter’s reading; the radio must be showing power');
    const cur = saved.get(band) ?? { meter: 0, drive: 0 };
    const next = +(cur.meter + 10 * Math.log10(w / shown)).toFixed(2);
    if (Math.abs(next) > 10) return setNote(`That would be ${next} dB: check the wattmeter and the band`);
    put(band, { ...cur, meter: next });
    setNote(`${band}: the meter read ${shown.toFixed(2)} W for ${w} W: trim ${next >= 0 ? '+' : ''}${next} dB`);
  };
  const field = (b: string, k: 'meter' | 'drive') => {
    const c = saved.get(b) ?? { meter: 0, drive: 0 };
    return (
      <input
        key={`${b}${k}${c[k]}`}
        defaultValue={c[k] ? String(c[k]) : ''}
        placeholder="0"
        inputMode="decimal"
        aria-label={`${b} ${k === 'meter' ? 'power meter trim' : 'drive trim'}, dB`}
        onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
        onBlur={(e) => {
          const v = e.target.value.trim() === '' ? 0 : parseFloat(e.target.value);
          if (!Number.isFinite(v) || v === c[k]) return;
          if (k === 'drive' && (v > 0 || v < -20)) return setNote('The drive trim: 0 to −20 dB');
          if (k === 'meter' && Math.abs(v) > 10) return setNote('The meter trim: within ±10 dB');
          put(b, { ...c, [k]: v });
        }}
      />
    );
  };
  return (
    <div className="calib pcal">
      <div className="calib-row">
        <span>While tuning{band ? ` on ${band}` : ''}, the wattmeter reads</span>
        <input value={meter} inputMode="decimal" aria-label="Wattmeter reading, W" onChange={(e) => setMeter(e.target.value)} />
        <span className="dim">W</span>
        <button className="btn" onClick={measure} title="Trims this band's power meter so it reads what the wattmeter does">
          Apply to the meter
        </button>
      </div>
      {note && (
        <div className="calib-row" role="status">
          {note}
        </div>
      )}
      <div className="oc-grid pcal-grid" role="table" aria-label="Power calibration by band">
        <div className="oc-head" role="row">
          <span role="columnheader">Band</span>
          <span role="columnheader">Meter dB</span>
          <span role="columnheader">Drive dB</span>
          <span />
        </div>
        {[...oc.BANDS.map((b) => b[0]), oc.GENERAL].map((b) => (
          <div className={`oc-row ${b === band ? 'here' : ''}`} role="row" key={b}>
            <span className="oc-band" role="cell">
              {b === oc.GENERAL ? 'other' : b}
            </span>
            <span role="cell">{field(b, 'meter')}</span>
            <span role="cell">{field(b, 'drive')}</span>
            <span />
          </div>
        ))}
      </div>
      <div className="calib-row dim">
        Meter: added to what the standard curve reads (forward and reflected; the power limit and the reflected trip follow it). Drive: taken off this band’s drive, to even the bands out. Not used
        under a transverter.
      </div>
    </div>
  );
}

const ATU_GROUP = 'Antenna tuner';

/** A radio's transmit limits: where it may transmit (IARU region, national additions) and the protection the server
 * enforces. Kept on the server; applied at once if the radio is running. */
type LimitKey = Exclude<keyof TxLimits, '$typeName' | '$unknown' | 'atu' | 'atuAuto' | 'ampTune'>;
const LIMITS: { key: LimitKey; group: string; label: string; unit: string; min: number; max: number; step: number; title: string; dflt?: number }[] = [
  { key: 'maxPowerW', group: 'Power', label: 'Maximum', unit: 'W', min: 0.1, max: 10, step: 0.1, title: 'The most forward power it will make (the drive is held under it)' },
  { key: 'maxReflectedW', group: 'Power', label: 'Reflected', unit: 'W', min: 0.05, max: 10, step: 0.05, title: 'Reflected power that stops transmitting at once (in the gateware)' },
  { key: 'swrBackoff', group: 'SWR', label: 'Back-off', unit: ':1', min: 1.1, max: 10, step: 0.1, title: 'Above this SWR the drive is reduced' },
  { key: 'swrTrip', group: 'SWR', label: 'Trip', unit: ':1', min: 1.2, max: 10, step: 0.1, title: 'Above this SWR transmitting stops (at or above the back-off)' },
  { key: 'swrGraceS', group: 'SWR', label: 'Grace', unit: 's', min: 0, max: 10, step: 0.5, title: 'From the start of each transmission, this long before the SWR stops it: a tuner recalling a saved setting (the back-off and the reflected-power trip still act)' },
  { key: 'timeoutS', group: 'Time-outs', label: 'Transmit', unit: 's', min: 1, max: 3600, step: 1, title: 'The longest single over' },
  { key: 'tuneTimeoutS', group: 'Time-outs', label: 'Tune', unit: 's', min: 1, max: 600, step: 1, title: 'The longest tune carrier' },
  { key: 'tempWarnC', group: 'PA temperature', label: 'Warning', unit: '°C', min: 20, max: 90, step: 1, title: 'The PA temperature that warns (at or under the trip)' },
  { key: 'tempBackoffC', group: 'PA temperature', label: 'Back-off', unit: '°C', min: 25, max: 90, step: 1, title: 'The PA temperature that reduces the drive (under the trip)' },
  { key: 'tempTripC', group: 'PA temperature', label: 'Trip', unit: '°C', min: 30, max: 90, step: 1, title: 'The PA temperature that stops transmitting' },
  { key: 'tempResumeC', group: 'PA temperature', label: 'Resume', unit: '°C', min: 20, max: 90, step: 1, title: 'Cooled to this, transmitting is allowed again (under the trip)' },
  { key: 'atuMaxSwr', group: ATU_GROUP, label: 'Maximum SWR', unit: ':1', min: 1.1, max: 10, step: 0.1, dflt: 1.3, title: 'A generic tuner: the SWR must hold steady at this or under for 2 s to be a match' },
  { key: 'atuMaxS', group: ATU_GROUP, label: 'Longest', unit: 's', min: 3, max: 60, step: 1, dflt: 6, title: 'A generic tuner: no match by then, the tune is given up' },
];
const WIDE = ['PA temperature', ATU_GROUP];

/** `part`: the limits (region, power, SWR, time-outs, temperatures) or the antenna tuner; each saves the other's
 * values as the server has them. */
function Limits({ r, part }: { r: RadioInfo; part: 'limits' | 'atu' }) {
  const send = useStore((s) => s.send);
  const saved = (): Record<string, string> => ({
    region: String(r.region || 1),
    country: r.country ?? '',
    atu: atu.kindOf(r.limits?.atu),
    auto: atu.autoOf(r.limits?.atuAuto),
    // (0: a server from before it, or not sent: its default shown)
    ...Object.fromEntries(LIMITS.map((l) => [l.key, String(+(r.limits?.[l.key] || l.dflt || 0).toFixed(2))])),
  });
  const [v, setV] = useState(saved);
  const key = JSON.stringify(saved());
  // (the server's values, when they change: after a save, or another page's)
  useEffect(() => setV(JSON.parse(key) as Record<string, string>), [key]);
  const changed = JSON.stringify(v) !== key;
  const groups = [...new Set(LIMITS.map((l) => l.group))].filter((g) => (g === ATU_GROUP) === (part === 'atu'));
  const bad = LIMITS.find((l) => {
    const n = parseFloat(v[l.key] ?? '');
    return !(n >= l.min && n <= l.max);
  });
  const save = () =>
    send({
      case: 'radioLimitsSet',
      value: {
        radioId: r.radioId,
        region: Number(v.region),
        country: v.country,
        limits: { ...Object.fromEntries(LIMITS.map((l) => [l.key, parseFloat(v[l.key]!)])), atu: v.atu, atuAuto: v.auto },
      },
    } as never);
  return (
    <div className="limits">
      {part === 'limits' && (
        <div className="limits-where">
          <label>
            <span>IARU region</span>
            <select value={v.region} onChange={(e) => setV({ ...v, region: e.target.value })}>
              <option value="1">1: Europe, Africa, Middle East</option>
              <option value="2">2: the Americas</option>
              <option value="3">3: Asia, Pacific</option>
            </select>
          </label>
          <label>
            <span>National additions</span>
            <select value={v.country} onChange={(e) => setV({ ...v, country: e.target.value })}>
              <option value="">None</option>
              <option value="GB">UK (60 m segments)</option>
            </select>
          </label>
        </div>
      )}
      <div className="limits-groups">
        {groups.map((g) => (
          <fieldset key={g} className={`limits-group ${WIDE.includes(g) ? 'wide' : ''}`}>
            {g !== ATU_GROUP && <legend>{g}</legend>}
            {g === ATU_GROUP && (
              <label className="limits-atu" title={atu.KINDS.find((k) => k[0] === v.atu)?.[2]}>
                <span>Type</span>
                <select value={v.atu} aria-label="Antenna tuner type" onChange={(e) => setV({ ...v, atu: e.target.value })}>
                  {atu.KINDS.map(([k, label, t]) => (
                    <option key={k} value={k} title={t}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
            )}
            {g === ATU_GROUP && (
              <label className={`limits-atu ${v.atu === 'none' ? 'off' : ''}`} title={atu.AUTOS.find((k) => k[0] === v.auto)?.[2]}>
                <span>On a band change</span>
                <select value={v.auto} disabled={v.atu === 'none'} aria-label="Tune on a band change" onChange={(e) => setV({ ...v, auto: e.target.value })}>
                  {atu.AUTOS.map(([k, label, t]) => (
                    <option key={k} value={k} title={t}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
            )}
            {LIMITS.filter((l) => l.group === g).map((l) => {
              const n = parseFloat(v[l.key] ?? '');
              const ok = n >= l.min && n <= l.max;
              const off = l.group === ATU_GROUP && v.atu !== 'generic';
              return (
                <label key={l.key} title={`${l.title} (${l.min}–${l.max} ${l.unit})`} className={`${ok ? '' : 'bad'} ${off ? 'off' : ''}`}>
                  <span>{l.label}</span>
                  <input
                    value={v[l.key]}
                    disabled={off}
                    inputMode="decimal"
                    aria-label={`${g}: ${l.label}, ${l.unit}`}
                    onChange={(e) => setV({ ...v, [l.key]: e.target.value })}
                    onKeyDown={(e) => e.key === 'Enter' && changed && !bad && save()}
                  />
                  <em>{l.unit}</em>
                </label>
              );
            })}
            {g === ATU_GROUP && v.atu !== 'none' && atu.autoNote(atu.autoOf(v.auto)) && <p className="limits-note">{atu.autoNote(atu.autoOf(v.auto))}</p>}
          </fieldset>
        ))}
      </div>
      <div className="limits-foot">
        {bad ? (
          <span className="warn">
            {bad.group}, {bad.label.toLowerCase()}: {bad.min}–{bad.max} {bad.unit}
          </span>
        ) : (
          <span className="dim">Applied at once, even while transmitting.</span>
        )}
        <button className="btn" disabled={!changed} onClick={() => setV(JSON.parse(key) as Record<string, string>)}>
          Undo
        </button>
        <button className="btn primary" disabled={!changed || !!bad} onClick={save}>
          Save
        </button>
      </div>
    </div>
  );
}

/** Remove a radio (its settings forgotten; discovery no longer adds it): two clicks. */
function RemoveRadio({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const [asking, setAsking] = useState(false);
  useEffect(() => {
    if (!asking) return;
    const t = window.setTimeout(() => setAsking(false), 5000);
    return () => window.clearTimeout(t);
  }, [asking]);
  const inUse = !!r.holder;
  return (
    <button
      className={`btn radio-remove ${asking ? 'warn' : ''}`}
      disabled={inUse}
      title={inUse ? 'In use: release it first' : 'Forget this radio and its settings; discovery won’t add it again (it can be added back)'}
      onClick={() => (asking ? (setAsking(false), send({ case: 'radioRemove', value: { radioId: r.radioId } } as never)) : setAsking(true))}
    >
      {asking ? 'Click again to remove' : 'Remove'}
    </button>
  );
}

/** Take a radio another session holds (two clicks): the server takes that session off the air and tells it who took
 * the radio; it doesn't take it back by itself. */
function StealRadio({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const [sure, setSure] = useState(false);
  useEffect(() => {
    if (!sure) return;
    const t = window.setTimeout(() => setSure(false), 5000);
    return () => window.clearTimeout(t);
  }, [sure]);
  const who = r.holder?.user ?? 'another session';
  return (
    <button
      className={`btn radio-steal ${sure ? 'warn' : ''}`}
      title={`Take this radio from ${who}: anything it is transmitting stops, and its pages are told you took it (they won’t take it back by themselves)`}
      onClick={() => (sure ? (setSure(false), send({ case: 'radioSteal', value: { radioId: r.radioId } } as never)) : setSure(true))}
    >
      {sure ? `Click again to take it from ${who}` : 'Steal'}
    </button>
  );
}

/** Add a radio by its address (one discovery doesn't reach: another subnet, a VPN). */
function AddRadio() {
  const send = useStore((s) => s.send);
  const [addr, setAddr] = useState('');
  const ok =
    /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.test(addr.trim()) &&
    addr
      .trim()
      .split('.')
      .every((p) => +p <= 255);
  return (
    <form
      className="picker-section"
      onSubmit={(e) => {
        e.preventDefault();
        if (!ok) return;
        send({ case: 'radioAdd', value: { address: addr.trim() } } as never);
        setAddr('');
      }}
    >
      <h3>Add a radio</h3>
      <p>For one the scan doesn’t find (on another subnet, or over a VPN): it must answer at that address.</p>
      <div className="picker-line">
        <input value={addr} placeholder="192.168.1.67" inputMode="decimal" aria-label="Radio’s IP address" onChange={(e) => setAddr(e.target.value)} />
        <button className="btn primary" type="submit" disabled={!ok}>
          Add
        </button>
      </div>
    </form>
  );
}

/** The password remote browsers sign in with: set from the server's own machine only; another is told how. */
function RemoteAccess({ listen }: { listen: boolean }) {
  const send = useStore((s) => s.send);
  const [pw, setPw] = useState<{ set: boolean; fixed: boolean; weak?: boolean } | null>(null);
  const [next, setNext] = useState('');
  const ask = () =>
    fetch('/api/info', { cache: 'no-store' })
      .then((r) => r.json() as Promise<{ password?: { set: boolean; fixed: boolean; weak?: boolean } | null }>)
      .then((i) => setPw(i.password ?? null))
      .catch(() => setPw(null));
  useEffect(() => void ask(), []);
  if (!pw)
    return !listen ? null : (
      <section className="picker-section">
        <h3>
          Remote access <span className="dim">listening only</span>
        </h3>
        <p>The server has no password set, so other computers on this network, this one among them, may listen but never transmit, and none from the internet may connect. {SET_PASSWORD}</p>
      </section>
    );
  const put = (token: string) => {
    send({ case: 'accessTokenSet', value: { token } } as never);
    setNext('');
    window.setTimeout(() => void ask(), 400);
  };
  return (
    <section className="picker-section">
      <h3>
        Remote access <span className={pw.set ? 'ok-text' : 'dim'}>{pw.set ? 'password set' : 'no password'}</span>
      </h3>
      <p>
        {pw.set
          ? 'Other computers sign in with this password to use the radios and transmit. Changing it signs every one of them out.'
          : 'Other computers on this network may listen but never transmit, and none from the internet may connect. Set a password to let them sign in and operate.'}{' '}
        This machine never needs it.
      </p>
      {pw.set && pw.weak && (
        <p className="warn-text" role="status">
          The password set is weaker than the rule now asks: it still works, but the internet link won’t turn on with it. {pw.fixed ? 'Change it where it was given.' : 'Set a new one below.'}
        </p>
      )}
      {pw.fixed ? (
        <p className="dim">It was given when the server started (--token or HL2TRX_TOKEN): change it there.</p>
      ) : (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!passwordProblem(next.trim())) put(next.trim());
          }}
        >
          <PasswordField value={next} onChange={setNext} label="Remote access password" placeholder={pw.set ? 'A new password' : 'A password'} />
          <div className="picker-line">
            <button className="btn primary" type="submit" disabled={passwordProblem(next.trim()) !== null}>
              {pw.set ? 'Change' : 'Set'}
            </button>
            {pw.set && (
              <button className="btn" type="button" onClick={() => put('')} title="Other computers on this network may then only listen, and the internet's none">
                Clear
              </button>
            )}
          </div>
        </form>
      )}
    </section>
  );
}

/** None, the gain only, or a family with a link (`link:` and its id). */
type AmpMode = string;

/** A linear amplifier after the radio: none; its gain only (the TX meters estimate its output, LIN); or one with a link
 *  to the server computer (a serial port, or the network: its state read back, its band following the transmit frequency where it
 *  can), chosen by maker and family from what this server has drivers for. Keying stays the radio's PTT output. */
function Amp({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const saved: AmpMode = r.ampKind ? `link:${r.ampKind}` : r.ampOn ? 'gain' : 'off';
  const [mode, setMode] = useState<AmpMode>(saved);
  useEffect(() => setMode(saved), [saved]);
  const [families, setFamilies] = useState<AMP.AmpFamily[] | null>(null);
  useEffect(() => {
    let live = true;
    AMP.families()
      .then((l) => live && setFamilies(l))
      .catch(() => live && setFamilies([]));
    return () => {
      live = false;
    };
  }, []);
  const [gain, setGain] = useState(r.ampGainDb > 0 ? String(+r.ampGainDb.toFixed(1)) : '');
  useEffect(() => setGain(r.ampGainDb > 0 ? String(+r.ampGainDb.toFixed(1)) : ''), [r.ampGainDb]);
  const g = Number(gain);
  const ok = gain.trim() !== '' && Number.isFinite(g) && g >= 0.1 && g <= 30;
  // Its max power: as set here (0: the default, the model's own as it reports it, or for the gain only the radio's
  // 5 W times the gain)
  const [rated, setRated] = useState(r.ampRatedW > 0 ? String(Math.round(r.ampRatedW)) : '');
  useEffect(() => setRated(r.ampRatedW > 0 ? String(Math.round(r.ampRatedW)) : ''), [r.ampRatedW]);
  const w = rated.trim() === '' ? 0 : Number(rated);
  const wOk = w === 0 || (Number.isFinite(w) && w >= 10 && w <= 2000);
  const live = useTxNow((s) => s.st?.amp);
  const bound = useStore((s) => s.bound === r.radioId);
  const putAmp = (on: boolean, db: number, ratedW = r.ampRatedW) => send({ case: 'radioAmpSet', value: { radioId: r.radioId, on, gainDb: db, ratedW } } as never);
  const putLink = (l: Partial<LinkSettings> & { kind: string; port: string }) => {
    // (a link's own readings take the gain estimate's place)
    if (l.port && r.ampOn) putAmp(false, r.ampGainDb);
    const v: LinkSettings = { baud: r.ampBaud, follow: r.ampFollow, autoPower: r.ampAutoPower, guard: r.ampGuard, ...l };
    send({ case: 'radioAmpLinkSet', value: { radioId: r.radioId, ...v } } as never);
  };
  const choose = (m: AmpMode) => {
    setMode(m);
    const kind = m.startsWith('link:') ? m.slice(5) : '';
    // (another family on the same port: its own speed, its settings kept)
    if (kind && r.ampPort && kind !== r.ampKind) putLink({ kind, port: r.ampPort, baud: 0 });
    if (!kind && r.ampKind) putLink({ kind: '', port: '' });
    if (m === 'off' && r.ampOn) putAmp(false, r.ampGainDb);
    if (m === 'gain' && ok && !r.ampOn) putAmp(true, g);
    // (another amplifier: its own max power, not the last one's)
    if (m !== saved && r.ampRatedW > 0) putAmp(m === 'gain' && ok, m === 'gain' && ok ? g : r.ampGainDb, 0);
  };
  const commit = () => {
    if (ok && (Math.abs(g - r.ampGainDb) > 1e-3 || !r.ampOn)) putAmp(true, g);
  };
  const putRated = (v: number) => {
    if (Math.abs(v - r.ampRatedW) > 1e-3) putAmp(r.ampOn, r.ampGainDb, v);
  };
  const commitRated = () => {
    if (wOk) putRated(w);
    else setRated(r.ampRatedW > 0 ? String(Math.round(r.ampRatedW)) : '');
  };
  const kind = mode.startsWith('link:') ? mode.slice(5) : '';
  const fam = families?.find((f) => f.kind === kind);
  return (
    <div className="radio-amp-box">
      <div className="radio-amp">
        <span>Linear amplifier</span>
        <select value={mode} aria-label="Linear amplifier" onChange={(e) => choose(e.target.value)}>
          <option value="off">None</option>
          <option value="gain">Gain only (the meters estimate its output)</option>
          {families &&
            AMP.byMaker(families).map(([maker, l]) => (
              <optgroup key={maker} label={maker}>
                {l.map((f) => (
                  <option key={f.kind} value={`link:${f.kind}`}>
                    {f.family}
                  </option>
                ))}
              </optgroup>
            ))}
          {kind && !fam && <option value={mode}>{families === null ? 'Reading the amplifiers…' : `${kind} (not on this server)`}</option>}
        </select>
        {mode === 'gain' && (
          <>
            <input
              className="numin"
              inputMode="decimal"
              value={gain}
              placeholder="gain"
              aria-label="Amplifier gain, dB"
              onChange={(e) => setGain(e.target.value.replace(/[^0-9.]/g, ''))}
              onBlur={commit}
              onKeyDown={(e) => e.key === 'Enter' && commit()}
            />
            <span className="dim">dB{ok ? ` (×${(10 ** (g / 10)).toFixed(1)}: the HL2's 5 W in, about ${Math.round(5 * 10 ** (g / 10))} W out)` : ' (0.1–30)'}</span>
          </>
        )}
      </div>
      {mode !== 'off' &&
        (() => {
          // (the default: the model's own, as it reports it; the gain only: the radio's 5 W times the gain)
          const model = kind && bound && live?.link === 'up' && live.ratedW > 0 ? { w: live.ratedW, name: live.model } : null;
          const def = mode === 'gain' ? (ok ? Math.round(5 * 10 ** (g / 10)) : 0) : model ? Math.round(model.w) : 0;
          const defText = mode === 'gain' ? (def ? `${def} W: the HL2's 5 W times the gain` : 'the HL2’s 5 W times the gain') : model ? `${def} W: the ${model.name}'s rating` : 'its model’s rating, once it has answered';
          return (
            <div className="radio-amp radio-amp-max">
              <span>Max power</span>
              <input
                className="numin"
                inputMode="numeric"
                value={rated}
                placeholder={def ? String(def) : 'default'}
                aria-label="Amplifier max power, W"
                title={`Its rated output (W): the meters' power scales turn amber above it, red past the most it should give. Empty: the default (${defText})`}
                onChange={(e) => setRated(e.target.value.replace(/[^0-9]/g, ''))}
                onBlur={commitRated}
                onKeyDown={(e) => e.key === 'Enter' && commitRated()}
              />
              <span className={!wOk ? 'warn' : 'dim'}>{!wOk ? 'W: 10 to 2000' : r.ampRatedW > 0 ? 'W, set here' : `W (default: ${defText})`}</span>
              <button
                type="button"
                className="btn"
                disabled={r.ampRatedW <= 0 && !rated}
                title={`Back to the default: ${defText}`}
                onClick={() => {
                  setRated('');
                  putRated(0);
                }}
              >
                Default
              </button>
            </div>
          );
        })()}
      {fam && <AmpLink key={fam.kind} r={r} fam={fam} put={(l) => putLink({ kind: fam.kind, ...(r.ampKind === fam.kind ? { port: r.ampPort } : { port: '', baud: 0 }), ...l })} />}
      {mode !== 'off' && <AmpTuneChoice r={r} />}
    </div>
  );
}

/** How the amplifier is treated while the antenna tuner tunes (kept with the radio's transmit limits). */
function AmpTuneChoice({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const now = atu.ampTuneOf(r.limits?.ampTune);
  const put = (t: atu.AmpTune) =>
    send({
      case: 'radioLimitsSet',
      value: {
        radioId: r.radioId,
        region: r.region || 1,
        country: r.country ?? '',
        // (the limits as the server has them; the tuner's own settings kept: "")
        limits: { ...Object.fromEntries(LIMITS.map((l) => [l.key, r.limits?.[l.key] ?? 0])), atu: '', atuAuto: '', ampTune: t },
      },
    } as never);
  const noTuner = atu.kindOf(r.limits?.atu) === 'none';
  return (
    <div className="radio-amp">
      <span>While the tuner tunes</span>
      <select value={now} aria-label="The amplifier while the antenna tuner tunes" title={atu.AMP_TUNES.find((k) => k[0] === now)?.[2]} onChange={(e) => put(e.target.value as atu.AmpTune)}>
        {atu.AMP_TUNES.map(([k, label, note]) => (
          <option key={k} value={k} title={note}>
            {label}
          </option>
        ))}
      </select>
      <span className="dim">{noTuner ? '(no antenna tuner set for this radio)' : atu.ampTuneNote(now, !!r.ampKind && !!r.ampPort)}</span>
    </div>
  );
}

interface LinkSettings {
  kind: string;
  port: string;
  baud: number;
  follow: boolean;
  autoPower: boolean;
  guard: boolean;
}

const OTHER = '\u0000other';

/** An amplifier's link: its serial port on the server computer (the system's names: COM3, /dev/ttyUSB0 or its
 *  /dev/serial/by-id name, /dev/cu.usbserial-...), its speed where it has a choice, a test, the settings its family
 *  offers, and how it's doing. */
function AmpLink({ r, fam, put }: { r: RadioInfo; fam: AMP.AmpFamily; put: (l: Partial<LinkSettings>) => void }) {
  const live = useTxNow((s) => s.st?.amp);
  const bound = useStore((s) => s.bound === r.radioId);
  const mine = r.ampKind === fam.kind;
  const set = mine && !!r.ampPort;
  const [ports, setPorts] = useState<AMP.SerialPort[] | null>(null);
  const [portsErr, setPortsErr] = useState('');
  const [port, setPort] = useState(mine ? r.ampPort : '');
  useEffect(() => setPort(mine ? r.ampPort : ''), [mine, r.ampPort]);
  const [typing, setTyping] = useState(false);
  const [test, setTest] = useState<{ busy: boolean; res?: AMP.TestResult } | null>(null);
  const baud = mine ? r.ampBaud : 0;
  const load = () => {
    setPortsErr('');
    AMP.ports()
      .then(setPorts)
      .catch((e: Error) => setPortsErr(e.message));
  };
  useEffect(() => {
    if (fam.serial) load();
  }, [fam.serial]);
  const known = !!ports?.some((p) => p.name === port);
  // (on the network: an address, typed; a family with both takes either)
  const netOnly = !fam.serial;
  const net = AMP.isNet(fam, port);
  const where = fam.net ? `${fam.net === 'http' ? 'its address' : 'or its address'} (192.168.1.50, or a name; :${fam.netPort} unless given)` : '';
  const pick = (v: string) => {
    if (v === OTHER) {
      setTyping(true);
      return;
    }
    setTyping(false);
    setPort(v);
    setTest(null);
    if (v) put({ port: v });
  };
  const run = () => {
    setTest({ busy: true });
    AMP.test(fam.kind, port, baud).then((res) => setTest({ busy: false, res }));
  };
  const st = bound && set && live && live.port === r.ampPort && live.caps?.kind === fam.kind ? AMP.statusText(live) : null;
  return (
    <div className="radio-amplink">
      {netOnly && (
        <form
          className="radio-amp"
          onSubmit={(e) => {
            e.preventDefault();
            if (port.trim()) {
              setTest(null);
              put({ port: port.trim() });
            }
          }}
        >
          <span className="dim">Address on the network</span>
          <input value={port} placeholder={`192.168.1.50 or a name (:${fam.netPort} unless given)`} aria-label="Amplifier network address" onChange={(e) => setPort(e.target.value)} />
          <button className="btn primary" type="submit" disabled={!port.trim() || port.trim() === r.ampPort}>
            Use
          </button>
          <button className="btn" type="button" disabled={!port.trim() || test?.busy} onClick={run} title={`Ask what's at the address, as ${fam.maker} ${fam.family} is asked (nothing that changes it is sent)`}>
            {test?.busy ? 'Testing…' : 'Test'}
          </button>
        </form>
      )}
      {!netOnly && (
        <div className="radio-amp">
          <span className="dim">{net && port ? 'Address on the network' : 'Port on the server computer'}</span>
          <select value={typing ? OTHER : port} aria-label="Amplifier serial port" onChange={(e) => pick(e.target.value)} onFocus={load}>
            <option value="">{ports === null && !portsErr ? 'Reading the ports…' : 'Choose a port…'}</option>
            {ports?.map((p) => (
              <option key={p.name} value={p.name}>
                {p.name}
                {p.description ? ` (${p.description})` : ''}
              </option>
            ))}
            {port && !known && ports !== null && <option value={port}>{port}{net ? '' : ' (not there now)'}</option>}
            <option value={OTHER}>{fam.net ? 'Another name, or a network address…' : 'Another name…'}</option>
          </select>
          <button className="btn" type="button" onClick={load} title="Read the server computer's serial ports again">
            Refresh
          </button>
          <button className="btn" type="button" disabled={!port || test?.busy} onClick={run} title={`Ask what's on the port, as ${fam.maker} ${fam.family} is asked (nothing that changes it is sent)`}>
            {test?.busy ? 'Testing…' : 'Test'}
          </button>
        </div>
      )}
      {fam.bauds.length > 1 && !net && (
        <div className="radio-amp">
          <span className="dim">Speed</span>
          <select
            value={baud}
            aria-label="Serial speed"
            disabled={!set}
            onChange={(e) => {
              setTest(null);
              put({ port: r.ampPort, baud: Number(e.target.value) });
            }}
          >
            <option value={0}>{fam.baudAuto ? 'Find it (each speed in turn)' : `${fam.defaultBaud} bit/s (as it comes)`}</option>
            {fam.bauds.map((b) => (
              <option key={b} value={b}>
                {b} bit/s
              </option>
            ))}
          </select>
          {!fam.baudAuto && <span className="dim">the speed the amplifier is set to</span>}
        </div>
      )}
      {typing && (
        <form
          className="radio-amp"
          onSubmit={(e) => {
            e.preventDefault();
            if (port.trim()) {
              setTyping(false);
              put({ port: port.trim() });
            }
          }}
        >
          <input value={port} placeholder={`COM3, /dev/ttyUSB0, /dev/cu.usbserial-…${where ? `, ${where}` : ''}`} aria-label="Serial port name" autoFocus onChange={(e) => setPort(e.target.value)} />
          <button className="btn primary" type="submit" disabled={!port.trim()}>
            Use
          </button>
        </form>
      )}
      {portsErr && <div className="warn">{portsErr}</div>}
      {test?.res && <div className={test.res.ok ? '' : 'warn'}>Test: {AMP.testText(test.res)}</div>}
      {fam.bandSet && (
        <label className="dec-check" title="Set the amplifier's band from the transmit frequency, while unkeyed, once the frequency rests on a band">
          <input type="checkbox" checked={!set || r.ampFollow} disabled={!set} onChange={(e) => put({ port: r.ampPort, follow: e.target.checked })} />
          Band follows the transmit frequency
        </label>
      )}
      {fam.powerOn && fam.powerOff && (
        <label className="dec-check" title="Switch the amplifier on when you take this radio, and off when you let it go. Changing settings meanwhile leaves it as it is">
          <input type="checkbox" checked={set && r.ampAutoPower} disabled={!set} onChange={(e) => put({ port: r.ampPort, autoPower: e.target.checked })} />
          Auto power: on with the radio taken, off when it's let go
        </label>
      )}
      {fam.guard && (
        <label
          className="dec-check"
          title="Refuse to transmit while the amplifier is in operate on another band than the transmit frequency's (moving to it, its band not known, or a frequency it has no band for). In standby it's bypassed: no check"
        >
          <input type="checkbox" checked={!set || r.ampGuard} disabled={!set} onChange={(e) => put({ port: r.ampPort, guard: e.target.checked })} />
          Transmit only when its band matches (in operate)
        </label>
      )}
      <div className="dim">
        {fam.note}
        {fam.driveFullW > 5 ? ` It wants about ${fam.driveFullW} W of drive for full output (${fam.driveMaxW} W at most): the HL2's 5 W gives less.` : ''}
      </div>
      {set && <div className={st ? st.tone : 'dim'}>{st ? st.text : bound ? 'Connecting…' : 'Connects while this radio is in use by you (its PTT output keys the amplifier)'}</div>}
    </div>
  );
}

/** The gateware panel of a row: open by itself when the radio needs the transmit gateware or is being flashed. */
/** The newest release's list, shared (fetched once per page), for the version lines; null until it's in. */
function useRelease(): FW.FwList | null {
  const [l, setL] = useState<FW.FwList | null>(null);
  useEffect(() => {
    let live = true;
    FW.list()
      .then((x) => live && setL(x))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);
  return l;
}

function GatewareSection({ r }: { r: RadioInfo }) {
  const needs = FW.needsGateware(r);
  const st = FW.gatewareStanding(r, useRelease()?.release);
  const flashing = /being updated/.test(r.engineReason);
  const [open, setOpen] = useState(needs || flashing);
  useEffect(() => {
    if (needs || flashing) setOpen(true);
  }, [needs, flashing]);
  return (
    <details className="radio-cal" open={open} onToggle={(e) => setOpen((e.target as HTMLDetailsElement).open)}>
      <summary>
        Gateware{' '}
        {needs ? (
          <span className="fw-need">· hl2trx needs the transmit gateware: flash it here</span>
        ) : (
          <span className="dim">
            · {r.gateware || 'unknown'}
            {flashing ? ' · being flashed' : ''}
          </span>
        )}
        {!needs && !flashing && st && (
          <span className={`fw-standing ${st.standing}`}>
            {' '}
            · {STANDING[st.standing]}
            {st.standing === 'behind' ? ` (${st.newest})` : ''}
          </span>
        )}
      </summary>
      <Gateware r={r} open={open} />
    </details>
  );
}

function MacSection({ r }: { r: RadioInfo }) {
  const changing = /MAC address is being changed/.test(r.engineReason);
  const [open, setOpen] = useState(changing || !!r.macTwin);
  useEffect(() => {
    if (changing || r.macTwin) setOpen(true);
  }, [changing, r.macTwin]);
  return (
    <details className="radio-cal" open={open} onToggle={(e) => setOpen((e.target as HTMLDetailsElement).open)}>
      <summary>
        MAC address{' '}
        {r.macTwin ? (
          <span className="fw-need">· another radio has the same one: change it here</span>
        ) : (
          <span className="dim">
            · {mac(r.mac)}
            {changing ? ' · being changed' : isShipped(mac(r.mac)) ? ' · as shipped' : ''}
          </span>
        )}
      </summary>
      <MacAddress r={r} open={open} />
    </details>
  );
}

/** Another of the station's radios: a receiver on it beside the one held (held receive only, never transmitting). */
function ReceiveHere({ r, bound }: { r: RadioInfo; bound: number }) {
  const s = H.stateOf(r, bound);
  return (
    <button
      className="btn"
      disabled={!s.ok}
      title={s.ok ? `A receiver on ${H.nameOf(r)} beside your radio: held receive only (it never transmits), let go with your radio` : `A receiver on ${H.nameOf(r)}: ${s.text}`}
      onClick={() => hl2ctl.listen(r.radioId)}
    >
      <SourceMark kind="hl2" size={12} /> Receiver here
    </button>
  );
}

function RadioRow({ r }: { r: RadioInfo }) {
  const send = useStore((s) => s.send);
  const bound = useStore((s) => s.bound);
  const access = useStore((s) => s.access);
  const mine = bound === r.radioId;
  const a = availabilityText(r);
  return (
    <li className={`radio-row ${mine ? 'mine' : ''}`}>
      <div className="radio-main">
        <RadioName r={r} />
        <span className="radio-meta">
          {r.address || 'no address'} · {mac(r.mac)}
          {r.gateware && ` · gateware ${r.gateware} · ${r.ddcCount} DDC`}
          {r.capabilities & 1 ? ' · transmit' : ' · receive only'}
        </span>
        <Clock r={r} />
        <RadioAntenna r={r} />
        <ReceiveOnly r={r} />
        {!!(r.capabilities & 1) && <Amp r={r} />}
        {mine && (
          <details className="radio-cal">
            <summary>Calibration</summary>
            <Calibrate r={r} />
          </details>
        )}
        {mine && (
          <details className="radio-cal">
            <summary>OC pins and filter board</summary>
            <OcPins r={r} />
          </details>
        )}
        {mine && !!(r.capabilities & 1) && (
          <details className="radio-cal">
            <summary>Power calibration</summary>
            <PowerCal r={r} />
          </details>
        )}
        {mine && (
          <details className="radio-cal">
            <summary>Transverters{r.transverters?.length ? ` (${r.transverters.length})` : ''}</summary>
            <Transverters r={r} />
          </details>
        )}
        {!r.receiveOnly && (
          <details className="radio-cal">
            <summary>
              Transmit limits{' '}
              <span className="dim">
                · {+(r.limits?.maxPowerW ?? 0).toFixed(1)} W, region {r.region || 1}
                {r.country ? ` + ${r.country}` : ''}
              </span>
            </summary>
            <Limits r={r} part="limits" />
          </details>
        )}
        {!r.receiveOnly && (
          <details className="radio-cal">
            <summary>
              Antenna tuner{' '}
              <span className="dim">
                · {atu.KINDS.find((k) => k[0] === atu.kindOf(r.limits?.atu))?.[1]}
                {atu.kindOf(r.limits?.atu) !== 'none' && atu.autoOf(r.limits?.atuAuto) !== 'none' ? `, ${atu.AUTOS.find((k) => k[0] === atu.autoOf(r.limits?.atuAuto))?.[1]} on a band change` : ''}
              </span>
            </summary>
            <Limits r={r} part="atu" />
          </details>
        )}
        {access === 'full' && !!r.gateware && <GatewareSection r={r} />}
        {access === 'full' && !!r.gateware && <MacSection r={r} />}
      </div>
      <span className={`radio-state ${a.tone}`}>{a.text}</span>
      {bound !== null && !mine && <ReceiveHere r={r} bound={bound} />}
      {!mine && <RemoveRadio r={r} />}
      {mine ? (
        <button className="btn" onClick={() => send({ case: 'radioRelease', value: { radioId: r.radioId } } as never)}>
          Release
        </button>
      ) : steal.canSteal(r, access) ? (
        <StealRadio r={r} />
      ) : (
        <button className="btn primary" disabled={r.availability !== Availability.AVAILABLE} onClick={() => send({ case: 'radioTake', value: { radioId: r.radioId } } as never)}>
          {bound !== null ? 'Switch' : 'Use'}
        </button>
      )}
    </li>
  );
}

/** The radio list: over the view while no radio is held, or when opened from the radio chip. */
export function RadioPicker() {
  const radios = useStore((s) => s.radios);
  const scanning = useStore((s) => s.scanning);
  const bound = useStore((s) => s.bound);
  const open = useStore((s) => s.pickerOpen);
  const connected = useStore((s) => s.connected);
  const error = useStore((s) => s.error);
  const taken = useStore((s) => s.taken);
  const send = useStore((s) => s.send);
  const set = useStore((s) => s.set);
  const auth = useStore((s) => s.auth);
  const access = useStore((s) => s.access);
  const trusted = useStore((s) => s.trusted);
  // (listening through an UberSDR receiver, a KiwiSDR (Offload) or a USB SDR with no radio: the list only when asked for)
  const remote = useStore((s) => Object.values(s.receivers).some((r) => offRadio(r)));
  const closable = bound !== null || remote;
  const ubOpen = useStore((s) => s.ubersdrOpen);
  const kiwiOpen = useStore((s) => s.kiwiOpen);
  const usbOpen = useStore((s) => s.usbOpen);
  if (!connected || (closable && !open) || ubOpen || kiwiOpen || usbOpen) return null;
  const listed = radios.filter((r) => !r.removed);
  const removed = radios.filter((r) => r.removed);
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && closable && set({ pickerOpen: false })}>
      <section className="picker" aria-label="Radios">
        <header>
          <h2>{bound === null ? 'Choose a radio' : 'Radios'}</h2>
          <button className="btn" disabled={scanning} onClick={() => send({ case: 'radioScan', value: {} } as never)}>
            {scanning ? 'Scanning…' : 'Scan'}
          </button>
          <button className="btn" title="Listen through an UberSDR receiver anywhere (no radio needed; transmit on a radio as usual)" onClick={() => set({ ubersdrOpen: true, pickerOpen: false })}>
            UberSDR…
          </button>
          <button
            className="btn"
            title="Listen on a KiwiSDR running the kiwi-offload firmware (no radio needed; every receiver control works; transmit on a radio as usual)"
            onClick={() => set({ kiwiOpen: true, pickerOpen: false })}
          >
            <SourceMark kind="kiwi" size={12} /> KiwiSDR (Offload)…
          </button>
          <button
            className="btn"
            title="Listen on an SDR plugged into this server’s USB: an SDRplay RSP or an Airspy HF+ (no radio needed; every receiver control works; transmit on a radio as usual)"
            onClick={() => set({ usbOpen: true, pickerOpen: false })}
          >
            <SourceMark kind="usb" size={12} /> USB SDRs…
          </button>
          {closable && (
            <button className="btn" onClick={() => set({ pickerOpen: false })} aria-label="Close">
              Close
            </button>
          )}
        </header>
        {taken && bound === null && (
          <p className="picker-taken" role="status">
            {taken.radio} was taken by session {taken.by}. It isn’t taken back by itself
            {access === 'full' ? ': steal it back below to use it again.' : '.'}
          </p>
        )}
        {error && <p className="picker-error">{error}</p>}
        {listed.length === 0 ? (
          <p className="picker-empty">{scanning ? 'Looking for radios…' : 'No radios found. Check the radio is powered and on this network, then scan, or add it by its address below.'}</p>
        ) : (
          <ul>
            {listed.map((r) => (
              <RadioRow key={r.radioId} r={r} />
            ))}
          </ul>
        )}
        {access === 'full' && (
          <div className="picker-foot">
            <AddRadio />
            {removed.length > 0 && (
              <section className="picker-section">
                <h3>Removed</h3>
                <p>On the network, but removed: discovery doesn’t add them.</p>
                {removed.map((r) => (
                  <div className="picker-line" key={r.radioId}>
                    <span className="radio-meta">
                      {r.name} · {r.address} · {mac(r.mac)}
                    </span>
                    <button className="btn" onClick={() => send({ case: 'radioAdd', value: { address: r.address } } as never)}>
                      Add back
                    </button>
                  </div>
                ))}
              </section>
            )}
            {(auth === 'local' || auth === 'listen') && <RemoteAccess listen={auth === 'listen'} />}
            {trusted && (
              <div className="picker-section">
                <Invite />
              </div>
            )}
            <Lookups />
            <CountryFile />
            {trusted && <BackupRestore />}
          </div>
        )}
        {access === 'full' && <AppVersion />}
      </section>
    </div>
  );
}

/** hl2trx's own version against the newest release's. */
function AppVersion() {
  const l = useRelease();
  if (!l) return null;
  const newest = l.release?.app;
  const st = newest ? FW.standing(l.app, newest) : null;
  return (
    <p className="picker-version dim">
      hl2trx {l.app}
      {st === 'behind' && l.release && (
        <>
          {' · '}
          <a className="fw-standing behind" href={l.release.url} target="_blank" rel="noreferrer">
            {newest} available
          </a>
        </>
      )}
      {st === 'current' && ' · up to date'}
      {st === 'ahead' && ` · newer than the release (${newest})`}
    </p>
  );
}

/** The current radio, in the top bar: opens the list. */
export function RadioChip() {
  const radios = useStore((s) => s.radios);
  const bound = useStore((s) => s.bound);
  const status = useStore((s) => s.status);
  const connected = useStore((s) => s.connected);
  const set = useStore((s) => s.set);
  const r = radios.find((x) => x.radioId === bound);
  return (
    <div className="radio-group">
      <button className="radio-chip" title={`${r ? `${r.name}: ${r.address}, gateware ${r.gateware}\n` : ''}Radios: choose one, its settings, and the password for other computers (Remote access)`} onClick={() => set({ pickerOpen: true })} aria-haspopup="dialog">
        <span className={`dot ${connected && status?.streaming ? 'on' : ''}`} aria-hidden />
        <span className="top-name">{r?.name ?? 'No radio'}</span>
        {r && status?.receiveOnly && <span className="top-meta">receive only</span>}
      </button>
      <TopClock />
      <StationChip />
    </div>
  );
}
