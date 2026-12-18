// The antenna rotator: its heading in the top bar (once set up), and its window (a dock window: it floats, docks and
// pops out; a dialog where there's no dock): the great-circle map (GcMap) beside the instrument panel: the heading
// (asked, Δ, turning rate and arrival), "Turn to" (a heading, a locator, a callsign through QRZ.com, the locator
// heard or CTY, a prefix or a country: short and long path, said where the place came from), nudges, Stop and
// Park, what's in the beam (countries, spots), and the settings (rotctld, its state and a test, the beamwidth, the
// park heading).

import { lazy, Suspense, useEffect, useMemo, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as rot from './rotctl';
import * as G from '../engine/gcmap';
import * as MH from '../engine/maidenhead';
import * as cty from '../engine/cty';
import * as grids from '../engine/grids';
import * as Q from '../engine/qrz';
import * as D from '../engine/dock';
import * as windows from '../engine/windows';
import { useStation } from '../engine/station';
import { edit as dockEdit, InPanel, useDock } from './Dock';
import type { MapLabel } from './GcMap';

const GcMap = lazy(() => import('./GcMap'));

/** Open the rotator's window (focused if it's already open). */
export function openRotator(): void {
  if (useDock.getState().docked) {
    if (!windows.focus('p-rotator')) dockEdit((l) => D.show(l, 'rotator', true));
  } else useStore.getState().set({ rotatorOpen: true });
}

export function RotatorButton() {
  const s = useStore((x) => x.rotator);
  const on = !!s?.enabled;
  const az = s?.hasPosition ? `${Math.round(G.norm(s.azimuth))}°` : '';
  return (
    <button
      className={`btn rot-btn ${on && !s?.connected ? 'warn' : ''} ${s?.moving ? 'moving' : ''}`}
      title={on ? `Rotator: ${s?.connected ? rot.readout(s) : s?.error || 'not connected'}` : 'Rotator: set up an antenna rotator (Hamlib rotctld)'}
      aria-label="Rotator"
      onClick={openRotator}
    >
      <span aria-hidden style={s?.hasPosition ? { display: 'inline-block', transform: `rotate(${s.azimuth}deg)` } : undefined}>
        ⇧
      </span>
      {az && <span className="rot-az">{az}</span>}
    </button>
  );
}

/** The window: in the dock, or a dialog without one. `rotatorOpen` (the panel commands, the button without a dock)
 * opens it. */
export function RotatorHost() {
  const docked = useDock((s) => s.docked);
  const open = useStore((s) => s.rotatorOpen);
  const set = useStore((s) => s.set);
  useEffect(() => {
    if (docked && open) {
      set({ rotatorOpen: false });
      openRotator();
    }
  }, [docked, open, set]);
  if (docked)
    return (
      <InPanel id="rotator">
        <RotatorPanel />
      </InPanel>
    );
  return open ? (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ rotatorOpen: false })}>
      <section className="picker rot" role="dialog" aria-label="Rotator">
        <header>
          <h2>Rotator</h2>
          <button className="btn" aria-label="Close" onClick={() => set({ rotatorOpen: false })}>
            ✕
          </button>
        </header>
        <RotatorPanel />
      </section>
    </div>
  ) : null;
}

const fmtKm = (km: number) => `${Math.round(km).toLocaleString()} km`;
const fmtDeg = (d: number) => `${Math.round(G.norm(d))}°`;

export function RotatorPanel() {
  const s = useStore((x) => x.rotator);
  const full = useStore((x) => x.access) === 'full';
  const spotsAll = useStore((x) => x.spots);
  const station = useStation();
  const can = full && !!s?.connected;
  const me = useMemo(() => MH.toLatLon(station.locator), [station.locator]);
  const [cfg, setCfg] = useState<rot.Config | null>(null);
  const [cfgErr, setCfgErr] = useState('');
  const [ctyTick, setCtyTick] = useState(0);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    rot.loadConfig().then(setCfg, (e: Error) => setCfgErr(e.message));
    if (full) void Q.loadAccount();
    const off = cty.onReady(() => setCtyTick((t) => t + 1));
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => {
      off();
      clearInterval(t);
    };
  }, [full]);

  // Turning: the rate and arrival from the readings.
  const motion = useRef(new G.Motion());
  const [mv, setMv] = useState<{ rate: number; eta: number | null }>({ rate: 0, eta: null });
  useEffect(() => {
    if (s?.hasPosition) setMv(motion.current.push(Date.now(), s.azimuth, s.targetAz, s.moving));
  }, [s]);

  const heading = s?.hasPosition ? G.norm(s.azimuth) : null;
  const beam = s?.beamDeg || cfg?.beam_deg || 60;
  const min = s?.minAz ?? 0;
  const max = s?.maxAz ?? 360;
  const save = (c: rot.Config) =>
    rot.saveConfig(c).then(
      (x) => (setCfg(x), setCfgErr('')),
      (e: Error) => setCfgErr(e.message),
    );

  // Short path or long: what Turn, a map click and the beam's lists go by (Short to begin with)
  const [long, setLong] = useState(false);
  const way = long ? 'lp' : 'sp';

  // "Turn to"
  const [text, setText] = useState('');
  const [found, setFound] = useState<G.Resolved | null>(null);
  const [finding, setFinding] = useState(false);
  const [findErr, setFindErr] = useState('');
  const lookups: G.Lookups = useMemo(
    () => ({ qrz: (c) => Q.record(c).then((f) => f?.record ?? null), heard: grids.gridOf, cty: cty.lookup, entities: cty.entities }),
    [],
  );
  const foundPaths = found?.where && me ? G.paths(me, found.where) : null;
  // (the heading last asked, for a while: nudges in quick succession add up, the server's "moving" a second behind)
  const asked = useRef<{ deg: number; t: number } | null>(null);
  const ask = (deg: number) => {
    asked.current = { deg: G.norm(deg), t: Date.now() };
    return rot.point(deg);
  };
  const turnTo = async (deg: number, what: string) => {
    if (!G.reaches(deg, min, max)) return notify(`Rotator: ${fmtDeg(deg)} is out of its range (${min}° to ${max}°)`);
    if (await ask(deg)) notify(`Rotator: turning to ${fmtDeg(deg)}${what ? ` for ${what}` : ''}`);
  };
  const find = async (andTurn: boolean) => {
    setFindErr('');
    const a = G.asked(text);
    if (a.kind === 'empty') return setFound(null);
    setFinding(true);
    const r = await G.resolve(text, lookups);
    setFinding(false);
    setFound(r);
    if (!r) return setFindErr(`Nothing found for “${text.trim()}”: a heading, a locator, a callsign, a prefix or a country`);
    if (r.where && !me) return setFindErr('Set your locator (Station) to turn to places');
    if (!andTurn || !can) return;
    if (r.deg !== undefined) void turnTo(r.deg, '');
    else if (r.where && me) void turnTo(G.paths(me, r.where)[way].deg, `${r.label}${long ? ', the long path' : ''} (${r.source})`);
  };
  // (a heading or a locator previews as it's typed; a callsign waits for Enter or Find: it may ask QRZ.com)
  useEffect(() => {
    const a = G.asked(text);
    if (a.kind === 'angle' || a.kind === 'locator') void G.resolve(text, lookups).then(setFound);
    else if (a.kind === 'empty') setFound(null);
    // (a callsign being typed: what was found for another one goes)
    else setFound((f) => (f && f.label.toUpperCase() === a.call.toUpperCase() ? f : null));
    setFindErr('');
  }, [text, lookups]);

  // In the beam
  const [tab, setTab] = useState<'countries' | 'spots'>('countries');
  const [hoverDeg, setHoverDeg] = useState<number | null>(null);
  const mine = cty.lookup(station.call)?.name ?? '';
  const pointing = heading ?? s?.targetAz ?? null;
  const countries = useMemo(
    () => (me && pointing !== null ? G.countriesInBeam(cty.entities(), me, G.norm(pointing), beam, long, mine) : []),
    [me, pointing === null ? null : Math.round(pointing), beam, long, mine, ctyTick],
  );
  const spots = useMemo(
    () =>
      me && pointing !== null
        ? G.spotsInBeam(
            spotsAll.filter((x) => x.expiresMs > now - 1000),
            me,
            G.norm(pointing),
            beam,
            long,
            grids.gridOf,
            cty.lookup,
          )
        : [],
    [me, pointing === null ? null : Math.round(pointing), beam, long, spotsAll, Math.floor(now / 30000), ctyTick],
  );
  const labels: MapLabel[] = useMemo(() => {
    // (most wanted first: the place asked for, then spots, then countries, the map labelling those it has room for)
    const out: MapLabel[] = [];
    if (found?.where) out.push({ key: 'place', text: found.label, where: found.where, kind: 'place' });
    for (const sp of spots.slice(0, 30)) out.push({ key: `s:${sp.call}`, text: sp.call, where: sp.where, kind: 'spot' });
    return out.concat(G.labelled(countries, 8).map((c) => ({ key: `c:${c.entity.name}`, text: c.entity.name, where: { lat: c.entity.lat, lon: c.entity.lon }, kind: 'country' as const })));
  }, [countries, spots, found]);
  const preview = hoverDeg ?? (foundPaths ? foundPaths[way].deg : found?.deg ?? null);

  const nudge = (by: number) => {
    const a = asked.current;
    const base = a && Date.now() - a.t < 3000 ? a.deg : s?.targetAz !== undefined && s.moving ? s.targetAz : s?.azimuth ?? 0;
    void ask(G.norm(Math.round(base) + by));
  };
  const stop = () => {
    asked.current = null;
    void rot.stop();
  };
  const link = rot.linkState(s, now);
  const sub: string[] = [];
  if (s?.targetAz !== undefined && heading !== null) {
    const d = Math.abs(G.diff(heading, s.targetAz));
    sub.push(`asked ${fmtDeg(s.targetAz)}`, `Δ ${d.toFixed(d < 10 ? 1 : 0)}°`);
  }
  if (s?.moving && mv.rate > 0.05) sub.push(`${mv.rate.toFixed(1)}°/s${mv.eta !== null ? ` · ~${Math.max(1, Math.round(mv.eta))} s` : ''}`);
  const cfgOpen = !s?.enabled || !s.connected;

  return (
    <div className="rotp-wrap">
      <section className="rotp" aria-label="Rotator">
        <div className="rotp-map">
          {me ? (
            <Suspense fallback={<div className="gc-loading dim">Loading the map…</div>}>
              <GcMap
                me={me}
                heading={heading}
                target={s?.moving || (s?.targetAz !== undefined && heading !== null && Math.abs(G.diff(heading, s.targetAz)) > 1) ? s?.targetAz : undefined}
                preview={preview}
                beam={beam}
                min={min}
                max={max}
                park={s?.parkDeg}
                labels={labels}
                moving={!!s?.moving}
                long={long}
                onWay={() => setLong((x) => !x)}
                onPick={can ? (deg, lp) => void turnTo(deg, lp ? 'the long path' : '') : null}
                onNudge={can ? nudge : null}
                onStop={can ? stop : null}
              />
            </Suspense>
          ) : (
            <div className="rotp-nomap">
              <p>The map is drawn from your station: set your locator to see it.</p>
              <button className="btn" onClick={() => useStore.getState().set({ stationOpen: true })}>
                Station…
              </button>
            </div>
          )}
        </div>

        <div className="rotp-side">
          <div className="rotp-head">
            <div className="rotp-az" aria-live="polite">
              {heading !== null ? `${heading.toFixed(0)}°` : '—'}
              {heading !== null && s && Math.abs(s.elevation) >= 0.5 && <span className="rotp-el"> el {s.elevation.toFixed(0)}°</span>}
            </div>
            <span className={`rotp-chip ${s?.moving ? 'moving' : link.kind}`} title={link.text}>
              {s?.moving ? 'Turning' : link.kind === 'ok' ? 'Ready' : link.kind === 'off' ? 'Off' : 'Not connected'}
            </span>
            <div className="rotp-sub dim">{sub.length ? sub.join(' · ') : heading !== null ? `range ${min}° to ${max}° · beam ${beam}°` : link.text}</div>
          </div>

          <div className="rotp-turn">
            <div className="rot-row rotp-way">
              <span className="seg" role="radiogroup" aria-label="Path">
                <button role="radio" aria-checked={!long} className={!long ? 'on' : ''} title="Turn the short way to places (map clicks, Turn, the lists). L on the map switches" onClick={() => setLong(false)}>
                  Short path
                </button>
                <button role="radio" aria-checked={long} className={long ? 'on' : ''} title="Turn the long way round to places: the opposite heading (map clicks, Turn, the lists). L on the map switches" onClick={() => setLong(true)}>
                  Long path
                </button>
              </span>
              <span className="dim rotp-way-h">{long ? 'Places by the long way round' : 'Places by the short way'}</span>
            </div>
            <div className="rot-row">
              <input
                className="rotp-in"
                value={text}
                placeholder="Heading, locator, callsign, prefix, country"
                aria-label="Turn to: a heading in degrees, a locator, a callsign, a prefix or a country"
                spellCheck={false}
                autoComplete="off"
                onChange={(e) => setText(e.target.value)}
                onKeyDown={(e) => e.key === 'Enter' && void find(true)}
              />
              <button className="btn primary" disabled={!can || !text.trim() || finding} onClick={() => void find(true)} title={`Turn there (the ${long ? 'long' : 'short'} path)`}>
                {finding ? '…' : 'Turn'}
              </button>
            </div>
            {findErr && <div className="warn-text rotp-msg">{findErr}</div>}
            {found && (found.where || found.deg === undefined) && (
              <div className="rotp-found">
                <div className="rotp-found-h">
                  {found.flag && <span className="flag">{cty.flag(found.flag)}</span>}
                  <b>{found.label}</b>
                  <span className="dim"> · {found.source}</span>
                  {found.where && <span className="mono dim"> · {G.locatorOf(found.where)}</span>}
                </div>
                {foundPaths && (
                  <div className="rotp-paths">
                    {(['sp', 'lp'] as const).map((k) => (
                      <div key={k} className={`rotp-path ${k === way ? 'on' : ''}`}>
                        <span className="rotp-k">{k === 'sp' ? 'Short' : 'Long'}</span>
                        <span className="mono">{fmtDeg(foundPaths[k].deg)}</span>
                        <span className="mono dim">{fmtKm(foundPaths[k].km)}</span>
                        <button
                          className={`btn ${k === way ? 'primary' : ''}`}
                          disabled={!can || !G.reaches(foundPaths[k].deg, min, max)}
                          title={G.reaches(foundPaths[k].deg, min, max) ? `Turn to ${fmtDeg(foundPaths[k].deg)} (the ${k === 'sp' ? 'short' : 'long'} path)` : 'Out of the rotator’s range'}
                          onMouseEnter={() => setHoverDeg(foundPaths[k].deg)}
                          onMouseLeave={() => setHoverDeg(null)}
                          onClick={() => void turnTo(foundPaths[k].deg, `${found.label}, the ${k === 'sp' ? 'short' : 'long'} path`)}
                        >
                          Turn
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>

          <div className="rot-row rotp-ctl">
            {[-10, -1, 1, 10].map((by) => (
              <button key={by} className="btn" disabled={!can} title={`Turn ${Math.abs(by)}° ${by < 0 ? 'anticlockwise' : 'clockwise'} (←/→ on the map${Math.abs(by) === 10 ? ', with Shift' : ''})`} onClick={() => nudge(by)}>
                {by > 0 ? `+${by}` : `−${-by}`}°
              </button>
            ))}
            <span className="grow" />
            <button className={`btn ${s?.moving ? 'danger' : ''}`} disabled={!can} title="Stop turning (Esc on the map)" onClick={stop}>
              Stop
            </button>
            <button
              className="btn"
              disabled={!can}
              title={s?.parkDeg !== undefined ? `Turn to the park heading, ${fmtDeg(s.parkDeg)} (P on the map; set in Settings)` : 'Turn to the rotator’s park position (a heading of your own: Settings)'}
              onClick={() => {
                asked.current = null;
                void rot.park();
              }}
            >
              Park
            </button>
          </div>
          {!full && <p className="dim rot-note">Sign in to move the rotator.</p>}

          <div className="rotp-beam">
            <div className="rotp-beam-h">
              <span className="seg" role="tablist">
                <button role="tab" aria-selected={tab === 'countries'} className={tab === 'countries' ? 'on' : ''} onClick={() => setTab('countries')}>
                  Countries <span className="dim">{countries.length}</span>
                </button>
                <button role="tab" aria-selected={tab === 'spots'} className={tab === 'spots' ? 'on' : ''} onClick={() => setTab('spots')}>
                  Spots <span className="dim">{spots.length}</span>
                </button>
              </span>
              <span className="grow" />
              {long && (
                <span className="rotp-lp" title="The lists are what's in the beam the long way round, and ⇧ turns the long path">
                  LP
                </span>
              )}
              <BeamWidth beam={beam} disabled={!full || !cfg} onSet={(b) => cfg && void save({ ...cfg, beam_deg: b })} />
            </div>
            <div className="rotp-list">
              {pointing === null ? (
                <p className="dim rotp-empty">The heading isn’t known yet.</p>
              ) : !me ? (
                <p className="dim rotp-empty">Set your locator to see what’s in the beam.</p>
              ) : tab === 'countries' ? (
                countries.length === 0 ? (
                  <p className="dim rotp-empty">No countries in the beam{long ? ' (long path)' : ''}.</p>
                ) : (
                  <table className="rotp-tab">
                    <thead>
                      <tr>
                        <th>Country</th>
                        <th>Pfx</th>
                        <th title="CQ zone">CQ</th>
                        <th className="num">Bearing</th>
                        <th className="num">km</th>
                        <th />
                      </tr>
                    </thead>
                    <tbody>
                      {countries.map((c) => (
                        <tr key={c.entity.name} onMouseEnter={() => setHoverDeg(c.deg)} onMouseLeave={() => setHoverDeg(null)}>
                          <td title={`${c.entity.name} · ${c.entity.continent} · CQ ${c.entity.cq} · ITU ${c.entity.itu}`}>
                            <span className="flag">{cty.flag(c.entity.iso2)}</span> {c.entity.name}
                          </td>
                          <td className="mono">{c.entity.prefix}</td>
                          <td className="dim">{c.entity.cq}</td>
                          <td className="num mono">{fmtDeg(c.deg)}</td>
                          <td className="num mono dim">{Math.round(c.km).toLocaleString()}</td>
                          <td>
                            <button className="btn rotp-go" disabled={!can || !G.reaches(c.deg, min, max)} title={`Turn to ${c.entity.name}: ${fmtDeg(c.deg)}`} onClick={() => void turnTo(c.deg, c.entity.name)}>
                              ⇧
                            </button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )
              ) : spots.length === 0 ? (
                <p className="dim rotp-empty">No spots in the beam{long ? ' (long path)' : ''}. Spots come from the cluster, RBN, PSK Reporter, POTA and FreeDV Reporter (Spots…).</p>
              ) : (
                <table className="rotp-tab">
                  <thead>
                    <tr>
                      <th>Call</th>
                      <th className="num">kHz</th>
                      <th>Mode</th>
                      <th className="num">Bearing</th>
                      <th title="How old the spot is">Age</th>
                      <th />
                    </tr>
                  </thead>
                  <tbody>
                    {spots.map((sp) => (
                      <tr
                        key={sp.call}
                        title={`${sp.call}: ${fmtDeg(sp.deg)}, ${fmtKm(sp.km)}${sp.placed === 'country' ? ' (its country’s centre: no locator heard)' : ''} · ${sp.source}`}
                        onMouseEnter={() => setHoverDeg(sp.deg)}
                        onMouseLeave={() => setHoverDeg(null)}
                      >
                        <td>
                          <span className="flag">{cty.flag(sp.flag)}</span> <span className="mono">{sp.call}</span>
                          {sp.placed === 'country' && (
                            <span className="dim" title="Placed at its country's centre (no locator heard)">
                              {' '}
                              ≈
                            </span>
                          )}
                        </td>
                        <td className="num mono">{(sp.hz / 1000).toFixed(1)}</td>
                        <td className="dim">{sp.mode}</td>
                        <td className="num mono">{fmtDeg(sp.deg)}</td>
                        <td className="dim">{age(now - sp.timeMs)}</td>
                        <td>
                          <button className="btn rotp-go" disabled={!can || !G.reaches(sp.deg, min, max)} title={`Turn to ${sp.call}: ${fmtDeg(sp.deg)}`} onClick={() => void turnTo(sp.deg, sp.call)}>
                            ⇧
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
          </div>

          <details className="rotp-cfg" open={cfgOpen}>
            <summary>
              Settings <span className={`rotp-link ${link.kind}`}>{link.text}</span>
            </summary>
            {cfg ? <Settings cfg={cfg} full={full} setCfg={setCfg} save={save} /> : <p className="dim">{cfgErr || 'Loading…'}</p>}
            {cfg && cfgErr && <p className="warn-text">{cfgErr}</p>}
          </details>
        </div>
      </section>
    </div>
  );
}

function age(ms: number): string {
  const m = Math.max(0, Math.round(ms / 60000));
  return m < 60 ? `${m}m` : `${Math.floor(m / 60)}h`;
}

/** The beamwidth, set where it's used (typed or stepped; saved for the station). */
function BeamWidth({ beam, disabled, onSet }: { beam: number; disabled: boolean; onSet: (b: number) => void }) {
  const [v, setV] = useState(String(beam));
  useEffect(() => setV(String(beam)), [beam]);
  const commit = () => {
    const n = Math.round(Number(v));
    if (!Number.isFinite(n) || n === beam) return setV(String(beam));
    onSet(Math.min(180, Math.max(10, n)));
  };
  return (
    <label className="rotp-bw" title="The antenna's beamwidth: the beam drawn on the map, and what's in it (for the station)">
      Beam
      <input type="number" min={10} max={180} step={5} value={v} disabled={disabled} aria-label="Beamwidth, degrees" onChange={(e) => setV(e.target.value)} onBlur={commit} onKeyDown={(e) => e.key === 'Enter' && commit()} />°
    </label>
  );
}

function Settings({ cfg, full, setCfg, save }: { cfg: rot.Config; full: boolean; setCfg: (c: rot.Config) => void; save: (c: rot.Config) => Promise<void> }) {
  const [test, setTest] = useState<rot.Probe | 'busy' | null>(null);
  const [park, setPark] = useState(cfg.park_deg === null ? '' : String(cfg.park_deg));
  useEffect(() => setPark(cfg.park_deg === null ? '' : String(cfg.park_deg)), [cfg.park_deg]);
  const savePark = () => {
    const t = park.trim();
    const n = Number(t);
    if (t === '') return void save({ ...cfg, park_deg: null });
    if (!Number.isFinite(n)) return setPark(cfg.park_deg === null ? '' : String(cfg.park_deg));
    void save({ ...cfg, park_deg: G.norm(n) });
  };
  return (
    <fieldset className="rot-cfg" disabled={!full}>
      <label className="rot-row">
        <input type="checkbox" checked={cfg.enabled} onChange={(e) => void save({ ...cfg, enabled: e.target.checked })} />
        Use a rotator (Hamlib rotctld)
      </label>
      <div className="rot-row">
        <label className="rot-row">
          Host
          <input className="rot-host" value={cfg.host} spellCheck={false} aria-label="rotctld host" onChange={(e) => setCfg({ ...cfg, host: e.target.value })} onBlur={() => void save(cfg)} />
        </label>
        <label className="rot-row">
          Port
          <input
            className="rot-port"
            type="number"
            min={1}
            max={65535}
            value={cfg.port}
            aria-label="rotctld port"
            onChange={(e) => setCfg({ ...cfg, port: Math.max(1, Math.min(65535, Math.round(Number(e.target.value) || 4533))) })}
            onBlur={() => void save(cfg)}
          />
        </label>
        <button
          className="btn"
          disabled={test === 'busy'}
          title="Try rotctld at this host and port (saved or not): its model, range and heading"
          onClick={() => {
            setTest('busy');
            void rot.probe(cfg.host, cfg.port).then(setTest);
          }}
        >
          {test === 'busy' ? 'Testing…' : 'Test'}
        </button>
      </div>
      {test && test !== 'busy' && (
        <p className={test.ok ? 'ok-text rot-note' : 'warn-text rot-note'} role="status">
          {test.ok
            ? `rotctld answered: ${test.model || 'a rotator'}, range ${test.min}° to ${test.max}°${test.azimuth !== null ? `, pointing at ${test.azimuth.toFixed(1)}°` : ''}`
            : test.error}
        </p>
      )}
      <div className="rot-row">
        <label className="rot-row" title="The antenna's beamwidth: the beam drawn on the map, and what's in it">
          Beamwidth
          <input
            className="rot-port"
            type="number"
            min={10}
            max={180}
            value={cfg.beam_deg}
            aria-label="Beamwidth, degrees"
            onChange={(e) => setCfg({ ...cfg, beam_deg: Number(e.target.value) })}
            onBlur={() => void save(cfg)}
          />
          °
        </label>
        <label className="rot-row" title="Where Park turns it. Empty: the rotator's own park position (rotctld's park)">
          Park at
          <input className="rot-port" inputMode="decimal" value={park} placeholder="its own" aria-label="Park heading, degrees" onChange={(e) => setPark(e.target.value)} onBlur={savePark} onKeyDown={(e) => e.key === 'Enter' && savePark()} />
          °
        </label>
      </div>
      <p className="dim rot-note">
        The server connects to rotctld (started as rotctld -m MODEL -r PORT; it listens on 4533 unless told otherwise), reads the heading each second, and if the link goes tries again: at once, then waiting
        longer each time, up to 20 s, for as long as it takes.
      </p>
    </fieldset>
  );
}
