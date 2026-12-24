// The propagation window: the current space weather (K and A indices, solar flux, sunspots, X-rays), the 3-day
// forecast (Kp by period, blackout and radiation storm chances), the HF bands' conditions by day and night, and VHF's
// aurora and sporadic-E. The server fetches it (engine/solar.ts); asked when the window opens and each half hour.

import { useEffect, useState } from 'react';
import { useStore } from '../store';
import * as SW from '../engine/solar';
import { openOpenings } from './openctl';

export function PropagationButton() {
  const set = useStore((s) => s.set);
  return (
    <button className="btn" title="Propagation: which bands are open and when, solar flux, K and A indices, the 3-day forecast, band conditions" aria-label="Propagation" onClick={() => set({ propOpen: true })}>
      ☀
    </button>
  );
}

export function PropagationDialog() {
  const open = useStore((s) => s.propOpen);
  if (!open) return null;
  return <Dialog />;
}

/** The space weather, asked now and each half hour while shown. */
function useSolar(): [SW.Solar | null, string] {
  const [solar, setSolar] = useState<SW.Solar | null>(null);
  const [err, setErr] = useState('');
  useEffect(() => {
    let live = true;
    const ask = () =>
      SW.fetchSolar()
        .then((s) => live && (setSolar(s), setErr('')))
        .catch((e: Error) => live && setErr(e.message));
    void ask();
    const iv = window.setInterval(() => void ask(), 30 * 60_000);
    return () => {
      live = false;
      window.clearInterval(iv);
    };
  }, []);
  return [solar, err];
}

/** The side panel's: the numbers that matter at a glance (K, A, flux, sunspots, X-rays), the HF bands by day and
 * night, today's highest Kp; the window for the rest. */
export function PropagationPanel() {
  const set = useStore((s) => s.set);
  const [solar, err] = useSolar();
  const b = solar?.bands ?? null;
  const f = solar?.forecast ?? null;
  const short: Record<string, string> = { 'K index': 'K', 'A index': 'A', 'Solar flux': 'SFI', Sunspots: 'SSN', 'X-rays': 'X-ray' };
  const cell = (v: string, level: SW.Level) => <span className={`prop-v lv-${level}`}>{v || '—'}</span>;
  return (
    <section className="rxp prop-panel" aria-label="Propagation">
      {err && !solar && <p className="prop-note warn-text">{err}</p>}
      <div className="prop-chips">
        {SW.cards(solar).map((c) => (
          <span key={c.title} className={`prop-chip lv-${c.level}`} title={`${c.title}: ${c.detail}. ${c.tip}`}>
            <span className="prop-t">{short[c.title] ?? c.title}</span>
            <span className="prop-cv">{c.value}</span>
          </span>
        ))}
      </div>
      <table className="prop-table prop-mini">
        <thead>
          <tr>
            <th>HF</th>
            <th>Day</th>
            <th>Night</th>
          </tr>
        </thead>
        <tbody>
          {SW.BAND_GROUPS.map((g, i) => (
            <tr key={g}>
              <th>{g}</th>
              <td>{cell(b?.day[i] ?? '', SW.bandLevel(b?.day[i] ?? ''))}</td>
              <td>{cell(b?.night[i] ?? '', SW.bandLevel(b?.night[i] ?? ''))}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="prop-foot">
        <span title="Today's highest Kp forecast, and the noise floor expected">
          Kp today {f ? cell(f.maxKp[0]!.toFixed(1), SW.kLevel(f.maxKp[0]!)) : '—'}
          {b?.signalNoise ? <> · noise {cell(b.signalNoise, SW.noiseLevel(b.signalNoise))}</> : null}
        </span>
        <span className="prop-acts">
          <button className="btn" title="Which bands are open now, to where, and when the others open; the beacons" onClick={() => openOpenings()}>
            Openings…
          </button>
          <button className="btn" title="The 3-day forecast, VHF, the solar wind and more" onClick={() => set({ propOpen: true })}>
            More…
          </button>
        </span>
      </div>
    </section>
  );
}

function Dialog() {
  const set = useStore((s) => s.set);
  const [solar, err] = useSolar();
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ propOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [set]);
  const f = solar?.forecast ?? null;
  const b = solar?.bands ?? null;
  const cell = (v: string, level: SW.Level) => <span className={`prop-v lv-${level}`}>{v || '—'}</span>;

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ propOpen: false })}>
      <section className="picker prop" role="dialog" aria-label="Propagation">
        <header>
          <h2>Propagation</h2>
          <span className="dim">{solar ? `fetched ${new Date(solar.fetchedMs).toISOString().slice(11, 16)} UTC` : err ? '' : 'asking…'}</span>
          <button className="btn primary" title="Which bands are open now, to where, and when the others open; the beacons" onClick={() => openOpenings()}>
            Openings…
          </button>
          <button className="btn" aria-label="Close" onClick={() => set({ propOpen: false })}>
            ✕
          </button>
        </header>
        <div className="prop-body">
          {err && <p className="devs-note warn-text">{err}</p>}
          <div className="prop-cards" aria-label="Now">
            {SW.cards(solar).map((c) => (
              <div key={c.title} className={`prop-card lv-${c.level}`} title={c.tip}>
                <span className="prop-t">{c.title}</span>
                <span className="prop-n">{c.value}</span>
                <span className="prop-d">{c.detail}</span>
              </div>
            ))}
          </div>
          <div className="prop-cols">
            <section aria-label="3-day forecast">
              <h3>3-day forecast</h3>
              <table className="prop-table">
                <thead>
                  <tr>
                    <th>UTC</th>
                    {[0, 1, 2].map((d) => (
                      <th key={d}>{f?.days[d] || '—'}</th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {SW.PERIODS.map((p, i) => (
                    <tr key={p}>
                      <th>{p}</th>
                      {[0, 1, 2].map((d) => (
                        <td key={d}>{f ? cell(f.kp[d]![i]!.toFixed(2), SW.kLevel(f.kp[d]![i]!)) : '—'}</td>
                      ))}
                    </tr>
                  ))}
                  <tr className="prop-sep">
                    <th title="The day's highest Kp">Max Kp</th>
                    {[0, 1, 2].map((d) => (
                      <td key={d}>{f ? cell(f.maxKp[d]!.toFixed(2), SW.kLevel(f.maxKp[d]!)) : '—'}</td>
                    ))}
                  </tr>
                  {(
                    [
                      ['R1-R2', 'r1r2', 'The chance of minor to moderate radio blackouts'],
                      ['R3+', 'r3', 'The chance of strong radio blackouts or worse'],
                      ['S1+', 's1', 'The chance of a solar radiation storm'],
                    ] as const
                  ).map(([name, k, tip]) => (
                    <tr key={k}>
                      <th title={tip}>{name}</th>
                      {[0, 1, 2].map((d) => (
                        <td key={d}>{f ? cell(`${f[k][d]}%`, SW.chanceLevel(f[k][d]!)) : '—'}</td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
              <p className="prop-note">{SW.rationale(f) || 'NOAA’s reasoning shows here when it’s published.'}</p>
            </section>
            <section aria-label="Band conditions">
              <h3>HF bands</h3>
              <table className="prop-table">
                <thead>
                  <tr>
                    <th>Band</th>
                    <th>Day</th>
                    <th>Night</th>
                  </tr>
                </thead>
                <tbody>
                  {SW.BAND_GROUPS.map((g, i) => (
                    <tr key={g}>
                      <th>{g}</th>
                      <td>{cell(b?.day[i] ?? '', SW.bandLevel(b?.day[i] ?? ''))}</td>
                      <td>{cell(b?.night[i] ?? '', SW.bandLevel(b?.night[i] ?? ''))}</td>
                    </tr>
                  ))}
                  <tr className="prop-sep">
                    <th title="The solar wind's speed at the Earth">Solar wind</th>
                    <td colSpan={2}>{cell(b && b.solarWind > 0 ? `${b.solarWind.toFixed(1)} km/s` : '', SW.windLevel(b?.solarWind ?? -1))}</td>
                  </tr>
                  <tr>
                    <th title="The geomagnetic field, as N0NBH assesses it">Geomagnetic</th>
                    <td colSpan={2}>{cell(b?.geomagField ?? '', SW.geomagLevel(b?.geomagField ?? ''))}</td>
                  </tr>
                  <tr>
                    <th title="The noise floor expected">Noise</th>
                    <td colSpan={2}>{cell(b?.signalNoise ?? '', SW.noiseLevel(b?.signalNoise ?? ''))}</td>
                  </tr>
                </tbody>
              </table>
              <h3>VHF</h3>
              <table className="prop-table">
                <tbody>
                  {(
                    [
                      ['Aurora', b?.vhfAurora],
                      ['Sporadic-E, N. America', b?.esNorthAmerica],
                      ['Sporadic-E, Europe', b?.esEurope],
                    ] as const
                  ).map(([name, v]) => (
                    <tr key={name}>
                      <th>{name}</th>
                      <td>{cell(v ?? '', SW.vhfLevel(v ?? ''))}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <p className="prop-note">Open: an aurora or sporadic-E is likelier than usual to carry VHF far.</p>
            </section>
          </div>
          <p className="prop-note">
            From NOAA’s Space Weather Prediction Center and N0NBH (hamqsl.com), through the server, every half hour at most.
            {solar?.errors.length ? ` Not reached this time: ${solar.errors.length} of 5 (the last known shown).` : ''}
          </p>
        </div>
      </section>
    </div>
  );
}
