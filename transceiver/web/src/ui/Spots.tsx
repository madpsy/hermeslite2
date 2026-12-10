// Spots: where they come from (each switched on here), and the list of those near what the receivers see, click to
// tune.

import * as P from '../engine/prefs';
import { useEffect, useMemo, useState } from 'react';
import { useStore } from '../store';
import * as S from '../engine/spots';
import { cleanCall, loadStation, saveStation } from '../engine/station';
import { Toggle } from './controls';
import * as spotsctl from './spotsctl';
import * as tune from './tunectl';

const STATE_TEXT: Record<string, string> = { connecting: 'Connecting…', connected: 'Connected', closed: 'Closed', off: 'Off' };

export function SpotsButton() {
  const n = useStore((s) => s.spots.length);
  const set = useStore((s) => s.set);
  return (
    <button className="btn spots-btn" title="Spots: DX cluster, POTA, PSKReporter, programs" aria-label={`Spots (${n})`} onClick={() => set({ spotsOpen: true })}>
      Spots{n > 0 && <span className="spots-n">{n > 999 ? '999+' : n}</span>}
    </button>
  );
}

export function SpotsDialog() {
  const open = useStore((s) => s.spotsOpen);
  if (!open) return null;
  return <Dialog />;
}

function Dialog() {
  const set = useStore((s) => s.set);
  const cfg = useStore((s) => s.spotCfg);
  const spots = useStore((s) => s.spots);
  const cluster = useStore((s) => s.clusterStatus);
  const err = useStore((s) => s.spotErr);
  const sel = useStore((s) => s.selectedRx);
  const layout = useStore((s) => s.layout);
  const [call, setCall] = useState(loadStation().call);
  const [host, setHost] = useState(cfg.host);
  const [scope, setScopeS] = useState(() => P.get('spotScope'));
  const setScope = (v: 'band' | 'all') => {
    setScopeS(v);
    P.put('spotScope', v);
  };
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const iv = window.setInterval(() => setNow(Date.now()), 15_000);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ spotsOpen: false });
    window.addEventListener('keydown', esc);
    return () => {
      window.clearInterval(iv);
      window.removeEventListener('keydown', esc);
    };
  }, [set]);
  const hostOk = spotsctl.parseHost(host) !== null;

  // The list: on the bands in view (or the selected receiver's), or everything; by frequency.
  const shown = useMemo(() => {
    if (scope === 'all') return [...spots].sort((a, b) => a.hz - b.hz);
    const bands = new Set<string>();
    for (const p of layout.panes) for (const b of S.bandsIn(p.center - p.span / 2, p.center + p.span / 2)) bands.add(b);
    if (sel !== null) for (const b of S.bandsIn(tune.dialOf(sel), tune.dialOf(sel))) bands.add(b);
    const edges = S.PSK_BANDS.filter(([n]) => bands.has(n));
    return spots.filter((s) => edges.some(([, lo, hi]) => s.hz >= lo && s.hz <= hi)).sort((a, b) => a.hz - b.hz);
  }, [spots, scope, layout, sel]);

  const applyHost = () => {
    if (host !== cfg.host) spotsctl.setCfg({ host: host.trim() });
  };

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ spotsOpen: false })}>
      <section className="picker spots" role="dialog" aria-label="Spots">
        <header>
          <h2>Spots</h2>
          <span className="dim">{spots.length} in all</span>
          <button className="btn" aria-label="Close" onClick={() => set({ spotsOpen: false })}>
            ✕
          </button>
        </header>
        <div className="spots-body">
          <section className="spots-src" aria-label="Sources">
            <div className="spots-row">
              <Toggle on={cfg.cluster} label="DX cluster" title="Follow a DX cluster (the server connects to it and logs in with your call)" onChange={(v) => spotsctl.setCfg({ cluster: v, host: host.trim() })} />
              <input
                className={`spots-host ${hostOk || !host ? '' : 'bad'}`}
                value={host}
                placeholder="host:port"
                aria-label="DX cluster host:port"
                spellCheck={false}
                autoCapitalize="off"
                onChange={(e) => setHost(e.target.value)}
                onBlur={applyHost}
                onKeyDown={(e) => e.key === 'Enter' && applyHost()}
              />
              <label className="spots-call" title="Your callsign: the cluster's login (the CW memories use it too)">
                <span className="st-l">My call</span>
                <input
                  value={call}
                  aria-label="My call"
                  spellCheck={false}
                  autoCapitalize="characters"
                  onChange={(e) => setCall(cleanCall(e.target.value))}
                  onBlur={() => {
                    saveStation({ ...loadStation(), call });
                    // (the cluster logs in again with it)
                    if (cfg.cluster) useStore.getState().send({ case: 'cluster', value: spotsctl.clusterConfig() } as never);
                  }}
                />
              </label>
              <span className={`spots-state ${cluster.state}`} role="status">
                {cfg.cluster ? `${STATE_TEXT[cluster.state] ?? cluster.state}${cluster.text ? `: ${cluster.text}` : ''}` : ''}
              </span>
            </div>
            <div className="spots-row">
              <Toggle on={cfg.pota} label="POTA" title="Parks on the Air activators (asked every 2 minutes)" onChange={(v) => spotsctl.setCfg({ pota: v })} />
              <Toggle on={cfg.psk} label="PSKReporter" title="Stations heard by others on the bands in view, the last 10 minutes (asked every 5 minutes a band)" onChange={(v) => spotsctl.setCfg({ psk: v })} />
              <Toggle on={cfg.tci} label="Programs" title="Spots from programs through TCI (skimmers, loggers)" onChange={(v) => spotsctl.setCfg({ tci: v })} />
              <Toggle on={cfg.labels} label="Labels" title="Spot labels on the panadapters (click one to tune)" onChange={(v) => spotsctl.setCfg({ labels: v })} />
              {(['pota', 'psk'] as const).map((k) => cfg[k] && err[k] ? <span key={k} className="spots-state closed">{S.SOURCE_NAME[k]}: {err[k]}</span> : null)}
            </div>
          </section>
          <div className="spots-row spots-scope" role="radiogroup" aria-label="Which spots">
            <button className={`btn ${scope === 'band' ? 'on' : ''}`} role="radio" aria-checked={scope === 'band'} onClick={() => setScope('band')}>
              Bands in view ({scope === 'band' ? shown.length : '…'})
            </button>
            <button className={`btn ${scope === 'all' ? 'on' : ''}`} role="radio" aria-checked={scope === 'all'} onClick={() => setScope('all')}>
              All ({spots.length})
            </button>
            <button className="btn" disabled={!spots.length} onClick={() => useStore.setState({ spots: [] })} title="Clear the list (the sources fill it again)">
              Clear
            </button>
          </div>
          {shown.length === 0 ? (
            <p className="picker-empty">{spots.length ? 'None on these bands.' : 'No spots yet: switch a source on.'}</p>
          ) : (
            <ul className="spots-list" aria-label="Spots, by frequency">
              {shown.slice(0, 500).map((s) => (
                <li key={S.key(s)}>
                  <button className="spots-item" title={`${s.comment}${s.spotter ? ` (de ${s.spotter})` : ''}`} onClick={() => spotsctl.tuneTo(s)}>
                    <span className="spots-f">{(s.hz / 1000).toFixed(1)}</span>
                    <span className="spots-c">{s.call}</span>
                    <span className="spots-m">{s.mode}</span>
                    <span className={`spots-s src-${s.source}`}>{s.source === 'cluster' ? 'DX' : s.source === 'psk' ? 'PSK' : s.source.toUpperCase()}</span>
                    <span className="spots-a">{S.age(now - s.timeMs)}</span>
                    <span className="spots-t">{s.comment}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      </section>
    </div>
  );
}
