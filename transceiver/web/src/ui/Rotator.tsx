// The antenna rotator: its heading in the top bar (once set up), and its window: a compass rose (the needle where it
// points, a dashed tick where it was asked; a click on it turns there), a heading typed and Turn, Stop, Park, and
// the rotctld it's reached through (signed-in pages).

import { useEffect, useState } from 'react';
import { notify, useStore } from '../store';
import * as rot from './rotctl';

export function RotatorButton() {
  const s = useStore((x) => x.rotator);
  const set = useStore((x) => x.set);
  const on = !!s?.enabled;
  const az = s?.hasPosition ? `${Math.round(((s.azimuth % 360) + 360) % 360)}°` : '';
  return (
    <button
      className={`btn rot-btn ${on && !s?.connected ? 'warn' : ''} ${s?.moving ? 'moving' : ''}`}
      title={on ? `Rotator: ${s?.connected ? rot.readout(s) : s?.error || 'not connected'}` : 'Rotator: set up an antenna rotator (Hamlib rotctld)'}
      aria-label="Rotator"
      onClick={() => set({ rotatorOpen: true })}
    >
      <span aria-hidden style={s?.hasPosition ? { display: 'inline-block', transform: `rotate(${s.azimuth}deg)` } : undefined}>
        ⇧
      </span>
      {az && <span className="rot-az">{az}</span>}
    </button>
  );
}

export function RotatorDialog() {
  const open = useStore((s) => s.rotatorOpen);
  return open ? <Dialog /> : null;
}

const SIZE = 220;

function Rose({ az, target, onPick }: { az: number | null; target?: number; onPick?: (deg: number) => void }) {
  const c = SIZE / 2;
  const r = c - 14;
  const at = (deg: number, rr: number) => [c + rr * Math.sin((deg * Math.PI) / 180), c - rr * Math.cos((deg * Math.PI) / 180)] as const;
  return (
    <svg
      className={`rot-rose ${onPick ? 'pick' : ''}`}
      width={SIZE}
      height={SIZE}
      viewBox={`0 0 ${SIZE} ${SIZE}`}
      role={onPick ? 'button' : 'img'}
      aria-label={az === null ? 'Heading unknown' : `Heading ${Math.round(az)}°${onPick ? ': click to turn' : ''}`}
      onClick={(e) => {
        if (!onPick) return;
        const b = e.currentTarget.getBoundingClientRect();
        onPick(rot.roseHeading(((e.clientX - b.left) * SIZE) / b.width, ((e.clientY - b.top) * SIZE) / b.height, SIZE));
      }}
    >
      <circle cx={c} cy={c} r={r} className="rot-ring" />
      {Array.from({ length: 36 }, (_, i) => {
        const d = i * 10;
        const [x1, y1] = at(d, r);
        const [x2, y2] = at(d, r - (d % 90 === 0 ? 10 : d % 30 === 0 ? 6 : 3));
        return <line key={d} x1={x1} y1={y1} x2={x2} y2={y2} className="rot-tick" />;
      })}
      {(['N', 'E', 'S', 'W'] as const).map((t, i) => {
        const [x, y] = at(i * 90, r - 20);
        return (
          <text key={t} x={x} y={y} className="rot-card" textAnchor="middle" dominantBaseline="central">
            {t}
          </text>
        );
      })}
      {target !== undefined && (() => {
        const [x1, y1] = at(target, r + 2);
        const [x2, y2] = at(target, r - 26);
        return <line x1={x1} y1={y1} x2={x2} y2={y2} className="rot-target" />;
      })()}
      {az !== null && (() => {
        const [x, y] = at(az, r - 8);
        return <line x1={c} y1={c} x2={x} y2={y} className="rot-needle" />;
      })()}
      <circle cx={c} cy={c} r={4} className="rot-hub" />
    </svg>
  );
}

function Dialog() {
  const set = useStore((s) => s.set);
  const s = useStore((x) => x.rotator);
  const full = useStore((x) => x.access) === 'full';
  const [cfg, setCfg] = useState<rot.Config | null>(null);
  const [err, setErr] = useState('');
  const [heading, setHeading] = useState('');
  useEffect(() => {
    rot.loadConfig().then(setCfg, (e: Error) => setErr(e.message));
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ rotatorOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [set]);
  const can = full && !!s?.connected;
  const turn = () => {
    const v = Number(heading);
    if (heading.trim() === '' || !Number.isFinite(v)) return notify('Type a heading in degrees');
    void rot.point(v);
  };
  const save = (c: rot.Config) =>
    rot.saveConfig(c).then(
      (x) => (setCfg(x), setErr('')),
      (e: Error) => setErr(e.message),
    );

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ rotatorOpen: false })}>
      <section className="picker rot" role="dialog" aria-label="Rotator">
        <header>
          <h2>Rotator</h2>
          <span className="dim" role="status">
            {!s?.enabled ? 'not set up' : s.connected ? `rotctld ${s.address}` : s.error || 'connecting…'}
          </span>
          <button className="btn" aria-label="Close" onClick={() => set({ rotatorOpen: false })}>
            ✕
          </button>
        </header>
        <div className="rot-body">
          <div className="rot-main">
            <Rose az={s?.hasPosition ? s.azimuth : null} target={s?.targetAz} onPick={can ? (d) => void rot.point(d) : undefined} />
            <div className="rot-side">
              <div className="rot-read">{s?.connected ? rot.readout(s) : '—'}</div>
              {s?.connected && s.error && <div className="warn-text">{s.error}</div>}
              <div className="rot-row">
                <input
                  className="rot-in"
                  inputMode="decimal"
                  value={heading}
                  placeholder="0–359"
                  aria-label="Heading, degrees"
                  disabled={!can}
                  onChange={(e) => setHeading(e.target.value)}
                  onKeyDown={(e) => e.key === 'Enter' && turn()}
                />
                <button className="btn primary" disabled={!can} onClick={turn}>
                  Turn
                </button>
              </div>
              <div className="rot-row">
                <button className="btn" disabled={!can} title="Stop turning" onClick={() => void rot.stop()}>
                  Stop
                </button>
                <button className="btn" disabled={!can} title="Turn to the rotator's park position" onClick={() => void rot.park()}>
                  Park
                </button>
              </div>
              <p className="dim rot-note">
                {full
                  ? 'Point it from a spot (⇧ in the Spots list), a lookup, or a right-click on any map. Range ' + (s ? `${s.minAz}° to ${s.maxAz}°` : '')
                  : 'Sign in to move the rotator.'}
              </p>
            </div>
          </div>
          {cfg && (
            <fieldset className="rot-cfg" disabled={!full}>
              <legend>rotctld (Hamlib)</legend>
              <label className="rot-row">
                <input type="checkbox" checked={cfg.enabled} onChange={(e) => void save({ ...cfg, enabled: e.target.checked })} />
                On
              </label>
              <label className="rot-row">
                Host
                <input className="rot-host" value={cfg.host} spellCheck={false} aria-label="rotctld host" onChange={(e) => setCfg({ ...cfg, host: e.target.value })} onBlur={() => void save(cfg)} />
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
              <p className="dim rot-note">The server connects to rotctld (started as rotctld -m MODEL -r PORT, listening on 4533 unless told otherwise) and reads the heading each second.</p>
            </fieldset>
          )}
          {err && <p className="warn-text">{err}</p>}
        </div>
      </section>
    </div>
  );
}
