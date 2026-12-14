// The WSPR map window (its own window, as the FT QSO window: WSPR has no QSOs): the stations the page's WSPR
// decoders heard, as a table or on a map (by SNR; placed in their grid square, or around their country's middle),
// over the last so many minutes (chosen). A click on a call looks it up.

import { useEffect, useMemo, useState } from 'react';
import * as host from '../engine/decoders/host';
import { skimmer } from '../engine/skim/skimmer';
import type { WsprDecode } from '../engine/decoders/wspr';
import * as cty from '../engine/cty';
import * as grids from '../engine/grids';
import * as LF from '../engine/logfields';
import * as P from '../engine/prefs';
import { heardWspr, type Heard } from '../engine/ftqsos';
import { fromStation } from '../engine/maidenhead';
import { create } from 'zustand';
import { Call, QsoMap } from './FtQsos';
import * as windows from '../engine/windows';
import { useBandPick } from './BandPick';
import { PlaceFilters, useCtyIn } from './PlaceFilters';
import { placePasses } from '../engine/ftfilter';

/** The window (engine/windows.ts). */
export const WSPR_WIN = 'wsprmap';

type From = 'decoders' | 'skimmer';
/** Whose decodes it shows: kept, and changed under it by what opens it (null: as kept). */
const useFrom = create<{ from: From | null }>(() => ({ from: null }));
const putFrom = (from: From) => (P.put('wsprMapFrom', from), useFrom.setState({ from }));

/** The WSPR map window opened (or brought forward), on the receivers' decoders or the skimmer. */
export function openWsprMap(from: From): void {
  putFrom(from);
  windows.open(WSPR_WIN, { size: { w: 900, h: 640 }, at: P.get('wsprMapWin'), onMoved: (g) => P.put('wsprMapWin', g) });
}

const SPANS = [10, 30, 60, 120, 240, 720, 1440];
const spanText = (m: number) => (m < 60 ? `${m} min` : `${m / 60} h`);
const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16);

/** Every WSPR decoder's decodes, or the skimmer's, in the order heard; again when any changes. */
function useWsprDecodes(from: From): WsprDecode[] {
  const [tick, setTick] = useState(0);
  useEffect(() => {
    if (from === 'skimmer') return skimmer().onDecodes(() => setTick((n) => n + 1));
    let offs: (() => void)[] = [];
    const watch = () => {
      for (const f of offs) f();
      offs = host.wsprInstances().map(([, i]) => i.subscribe(() => setTick((n) => n + 1)));
      setTick((n) => n + 1);
    };
    watch();
    const offHost = host.onChange(watch);
    return () => {
      offHost();
      for (const f of offs) f();
    };
  }, [from]);
  return useMemo(() => {
    void tick;
    if (from === 'skimmer') return [...skimmer().wsprDecodes()].sort((a, b) => a.periodMs - b.periodMs || a.id - b.id);
    const all = host.wsprInstances().flatMap(([, i]) => i.get().decodes);
    return host.wsprInstances().length > 1 ? all.sort((a, b) => a.periodMs - b.periodMs || a.id - b.id) : all;
  }, [tick, from]);
}

export function WsprMapWindow() {
  const [view, setView] = useState(() => P.get('wsprMapView'));
  const [span, setSpan] = useState(() => P.get('wsprMapSpan'));
  const [labels, setLabels] = useState(() => P.get('wsprMapLabels'));
  const [place, setPlace] = useState<{ countries: string[]; continents: string[] }>({ countries: [], continents: [] });
  const ctyIn = useCtyIn();
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 10_000);
    return () => window.clearInterval(t);
  }, []);
  const from = useFrom((s) => s.from) ?? P.get('wsprMapFrom');
  const { decodes, pick } = useBandPick(useWsprDecodes(from));
  const all = useMemo(() => heardWspr(decodes, Math.max(now, Date.now()), span * 60_000), [decodes, now, span]);
  const heard = useMemo(() => all.filter((h) => placePasses(place, cty.lookup(h.call))), [all, place, ctyIn]);
  const putView = (v: 'table' | 'heard') => (P.put('wsprMapView', v), setView(v));
  const putSpan = (v: number) => (P.put('wsprMapSpan', v), setSpan(v));
  const putLabels = (v: boolean) => (P.put('wsprMapLabels', v), setLabels(v));
  return (
    <div className="ftq">
      <div className="ftq-bar">
        <div className="seg" role="radiogroup" aria-label="Show">
          {(
            [
              ['table', 'Heard', 'The stations heard, as a table'],
              ['heard', 'Map', 'The stations heard, on a map, by SNR'],
            ] as const
          ).map(([k, t, title]) => (
            <button key={k} type="button" role="radio" aria-checked={view === k} className={`btn ${view === k ? 'on' : ''}`} title={title} onClick={() => putView(k)}>
              {t}
            </button>
          ))}
        </div>
        <label className="ftq-field" title="How far back to look">
          Last
          <select value={span} onChange={(e) => putSpan(Number(e.target.value))}>
            {(SPANS.includes(span) ? SPANS : [...SPANS, span].sort((a, b) => a - b)).map((m) => (
              <option key={m} value={m}>
                {spanText(m)}
              </option>
            ))}
          </select>
        </label>
        {(from === 'skimmer' || skimmer().settings.on) && (
          <label className="ftq-field" title="Whose WSPR: the receivers’ decoders, or the skimmer’s bands">
            From
            <select value={from} onChange={(e) => putFrom(e.target.value as From)}>
              <option value="decoders">Decoders</option>
              <option value="skimmer">Skimmer</option>
            </select>
          </label>
        )}
        {pick}
        <PlaceFilters f={place} onChange={setPlace} what="stations" />
        {view === 'heard' && (
          <label className="dec-check" title="Every call labelled on the map (else on hovering)">
            <input type="checkbox" checked={labels} onChange={(e) => putLabels(e.target.checked)} />
            Calls
          </label>
        )}
        <span className="ftq-count">{`${heard.length} station${heard.length === 1 ? '' : 's'} heard`}</span>
      </div>
      {from === 'decoders' && host.wsprInstances().length === 0 && <p className="dim ftq-empty">No WSPR decoder is running: start one from a receiver’s Decode menu.</p>}
      {view === 'table' ? <HeardTable heard={heard} /> : <QsoMap view="heard" qsos={[]} heard={heard} labels={labels} />}
    </div>
  );
}

function HeardTable({ heard }: { heard: Heard[] }) {
  return (
    <div className="ftq-list">
      <table className="dec-table ftq-table">
        <thead>
          <tr>
            <th>Last</th>
            <th>Band</th>
            <th className="ftq-pair">Call</th>
            <th className="dec-cty">Country</th>
            <th>Grid</th>
            <th className="num" title="Distance from this station's locator, km">km</th>
            <th className="num" title="The power it sent, dBm">dBm</th>
            <th className="num" title="The newest SNR, dB (in 2.5 kHz)">dB</th>
            <th className="num" title="The best SNR in the time shown">Best</th>
            <th className="num" title="Drift, Hz/min">Drift</th>
            <th className="num" title="Spots in the time shown">Spots</th>
            <th className="num" title="Audio frequency, Hz above the dial">Freq</th>
          </tr>
        </thead>
        <tbody>
          {heard.map((h) => {
            const e = cty.lookup(h.call);
            const g = h.grid || grids.gridOf(h.call);
            const p = g ? fromStation(g) : null;
            return (
              <tr key={h.call}>
                <td>{hhmm(h.lastMs)}</td>
                <td>{LF.bandOf(h.dialHz)}</td>
                <td className="ftq-pair">
                  <Call call={h.call} heard />
                </td>
                <td className="dec-cty">{e?.name ?? ''}</td>
                <td>{g}</td>
                <td className="num">{p ? Math.round(p.km) : ''}</td>
                <td className="num">{h.dbm ?? ''}</td>
                <td className="num">{h.snr}</td>
                <td className="num">{h.best}</td>
                <td className="num">{h.drift ?? ''}</td>
                <td className="num">{h.count}</td>
                <td className="num">{Math.round(h.freq)}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {!heard.length && <p className="dim ftq-empty">No stations heard in this time.</p>}
    </div>
  );
}
