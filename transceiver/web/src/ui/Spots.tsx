// Spots: where they come from (each switched on here), the clusters' consoles (commands, startup commands, posting a
// spot), the labels' colours by what the logbook has worked, the filters (the labels follow them too), and the list of
// those near what the receivers see, click to tune.

import * as P from '../engine/prefs';
import { useEffect, useMemo, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as S from '../engine/spots';
import { useStation } from '../engine/station';
import { Toggle } from './controls';
import * as spotsctl from './spotsctl';
import * as tune from './tunectl';
import * as LB from '../engine/logbook';
import * as W from '../engine/worked';
import * as SG from '../engine/sigscan';
import * as F from '../engine/spotfilter';
import { splitText } from '../engine/spotsplit';
import * as cty from '../engine/cty';
import * as rot from './rotctl';
import { WantStar } from './Watching';
import { markOf } from './needctl';
import { useFdv } from './fdvctl';
import { openFor } from './openctl';

const STATE_TEXT: Record<string, string> = { connecting: 'Connecting…', connected: 'Connected', closed: 'Closed', off: 'Off' };

export function SpotsButton() {
  const all = useStore((s) => s.spots.length);
  const n = spotsctl.useShown().length;
  const filter = useStore((s) => s.spotCfg.filter);
  const set = useStore((s) => s.set);
  const some = F.filtering(filter);
  const big = (x: number) => (x > 999 ? '999+' : x);
  return (
    <button
      className={`btn spots-btn ${some ? 'filtering' : ''}`}
      title={some ? `${n} of ${all} spots shown, in the list and on the spectrum: ${F.filterText(filter)}. Click: the filters, and Show all` : 'Spots: DX cluster, RBN, POTA, SOTA, WWFF, PSKReporter, programs'}
      aria-label={some ? `Spots (${n} of ${all} shown: filtered)` : `Spots (${all})`}
      onClick={() => set({ spotsOpen: true })}
    >
      Spots{(all > 0 || some) && <span className="spots-n">{some ? `${big(n)} of ${big(all)}` : big(all)}</span>}
    </button>
  );
}

/** On the phone's More button, which has the Spots button inside it: spots are being hidden. */
export function FilteredDot() {
  const on = useStore((s) => F.filtering(s.spotCfg.filter));
  return on ? <span className="spots-hid">filter</span> : null;
}

/** The filters: chips, each one click, what each hides beside it, how many are hidden in all and Show all. */
function FilterRow({ spots }: { spots: S.Spot[] }) {
  const f = useStore((s) => s.spotCfg.filter);
  const log = LB.useLog((l) => l.version);
  const book = LB.useLog((l) => LB.activeBook(l));
  const [more, setMore] = useState(false);
  const on = F.filtering(f);
  const now = on ? f : F.FILTER_DEFAULTS;
  const by = useMemo(
    () => (on ? spotsctl.hiddenBy(spots, f) : null),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [spots, f, on, log, book],
  );
  const hidden = spots.length - spotsctl.passing(spots).length;
  const me = spotsctl.myContinent();
  const chip = (key: string, label: string, sel: boolean, title: string, p: Partial<F.SpotFilter>, off = false) => (
    <button key={key} type="button" className={`btn ${sel ? 'on' : ''}`} aria-pressed={sel} disabled={off} title={title} onClick={() => spotsctl.setFilter(p)}>
      {sel ? '✓ ' : ''}
      {label}
    </button>
  );
  const hides = (r: F.Rule, sel: boolean) => (sel && by ? <span className="spots-state">hides {by[r]}</span> : null);
  const wantsBook = 'Wants a logbook: open one in the Log window';
  const extra = F.anyChosen({ ...now, needed: false, modes: [], worked: '', de: me && now.de.length === 1 && now.de[0] === me ? [] : now.de });
  const open = more || extra;
  return (
    <section className={`spots-filter ${on ? 'on' : ''}`} aria-label="Filters">
      <div className="spots-row">
        <span className="spots-lab">Show only</span>
        {chip('needed', 'Needed', now.needed, book ? 'Countries you haven’t worked, or not on the band, or not in the mode there (by the logbook in use)' : wantsBook, { needed: !now.needed }, !book && !now.needed)}
        {hides('needed', now.needed)}
        {chip('worked', 'Not worked yet', now.worked === 'band', book ? 'Stations not in your logbook on that band (park and summit activators: not today)' : wantsBook, { worked: now.worked === 'band' ? '' : 'band' }, !book && !now.worked)}
        {hides('worked', now.worked === 'band')}
        {F.GROUPS.map((g) => chip(g, F.GROUP_NAME[g], now.modes.includes(g), `${F.GROUP_NAME[g]} spots (one naming no mode goes by the band plan)`, { modes: F.toggled(now.modes, g) }))}
        {hides('modes', now.modes.length > 0)}
        {me && chip('de-me', `Heard in ${me}`, now.de.includes(me), `Spotted by stations in your own continent (${me}), so more likely to be heard here`, { de: F.toggled(now.de, me) })}
        {me && !open && hides('de', now.de.length > 0)}
        {!extra && (
          <button type="button" className={`btn ${more ? 'on' : ''}`} aria-expanded={more} onClick={() => setMore(!more)}>
            More filters
          </button>
        )}
      </div>
      {open && (
        <>
          <div className="spots-row" role="group" aria-label="Bands">
            <span className="spots-lab">Bands</span>
            {F.FILTER_BANDS.map((b) => chip(b, b.replace('m', ' m'), now.bands.includes(b), `Spots on ${b.replace('m', ' m')}`, { bands: F.toggled(now.bands, b) }))}
            {hides('bands', now.bands.length > 0)}
          </div>
          <div className="spots-row" role="group" aria-label="Stations in">
            <span className="spots-lab">Stations in</span>
            {F.CONTS.map((c) => chip(c, c, now.conts.includes(c), `Stations in ${F.CONT_NAME[c]}`, { conts: F.toggled(now.conts, c) }))}
            {hides('conts', now.conts.length > 0)}
          </div>
          <div className="spots-row" role="group" aria-label="Heard in">
            <span className="spots-lab">Heard in</span>
            {F.CONTS.map((c) => chip(c, c, now.de.includes(c), `Spotted by stations in ${F.CONT_NAME[c]}`, { de: F.toggled(now.de, c) }))}
            {hides('de', now.de.length > 0)}
          </div>
          <div className="spots-row" role="group" aria-label="Not worked">
            <span className="spots-lab">Not worked</span>
            {chip('wb', 'On the band', now.worked === 'band', 'Stations not in your logbook on that band', { worked: now.worked === 'band' ? '' : 'band' }, !book && !now.worked)}
            {chip('wm', 'On the band in the mode', now.worked === 'mode', 'Stations not in your logbook on that band in that kind of mode (CW, phone or data)', { worked: now.worked === 'mode' ? '' : 'mode' }, !book && !now.worked)}
            {hides('worked', now.worked === 'mode')}
          </div>
        </>
      )}
      <div className="spots-row spots-hidden" role="status">
        {on ? (
          <>
            <b>{hidden === 0 ? 'No spots hidden now' : `${hidden} of ${spots.length} spots hidden`}</b>
            <span className="spots-state">here and on the spectrum</span>
            <button type="button" className="btn" title="Every spot shown again (Filter again brings these choices back)" onClick={() => spotsctl.filterOn(false)}>
              Show all
            </button>
          </>
        ) : F.anyChosen(f) ? (
          <button type="button" className="btn" title={F.filterText({ ...f, on: true })} onClick={() => spotsctl.filterOn(true)}>
            Filter again: {F.filterText({ ...f, on: true })}
          </button>
        ) : null}
      </div>
    </section>
  );
}

/** What the station would fill of what the Needed panel looks for ("NEW", "40m"), why in its tooltip. */
function NeedMark({ s }: { s: S.Spot }) {
  const m = S.SOURCES.includes(s.source) && s.source !== 'eibi' ? markOf(s) : null;
  return m && <span className="spots-need" title={m.text}>{m.badge}</span>;
}

export function SpotsDialog() {
  const open = useStore((s) => s.spotsOpen);
  if (!open) return null;
  return <Dialog />;
}

function Dialog() {
  const set = useStore((s) => s.set);
  const cfg = useStore((s) => s.spotCfg);
  const every = useStore((s) => s.spots);
  const spots = spotsctl.useShown();
  const cluster = useStore((s) => s.clusterStatus);
  const rbn = useStore((s) => s.rbnStatus);
  const full = useStore((s) => s.access) === 'full';
  const canRot = useStore((s) => s.access === 'full' && !!s.rotator?.connected);
  const [rbnHost, setRbnHost] = useState(cfg.rbnHost);
  const err = useStore((s) => s.spotErr);
  const fdv = useFdv((f) => f.list);
  const sel = useStore((s) => s.selectedRx);
  const layout = useStore((s) => s.layout);
  const call = useStation().call;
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
  const rbnOk = spotsctl.parseHost(rbnHost) !== null;

  // The list: on the bands in view (or the selected receiver's), or everything; by frequency.
  const shown = useMemo(() => {
    if (scope === 'all') return [...spots].sort((a, b) => a.hz - b.hz);
    const bands = new Set<string>();
    for (const p of layout.panes) for (const b of S.bandsIn(p.center - p.span / 2, p.center + p.span / 2)) bands.add(b);
    if (sel !== null) for (const b of S.bandsIn(tune.dialOf(sel), tune.dialOf(sel))) bands.add(b);
    const edges = S.PSK_BANDS.filter(([n]) => bands.has(n));
    return spots.filter((s) => edges.some(([, lo, hi]) => s.hz >= lo && s.hz <= hi)).sort((a, b) => a.hz - b.hz);
  }, [spots, scope, layout, sel]);

  // Each spot's colour class, by what the logbook has worked (when that's on).
  const log = LB.useLog((l) => l.version);
  const workedBy = useMemo(() => {
    const m = new Map<S.Spot, W.SpotWorked | null>();
    if (cfg.worked) for (const s of shown.slice(0, 500)) m.set(s, spotsctl.workedOf(s));
    return m;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shown, cfg.worked, log]);
  const worked = (s: S.Spot) => workedBy.get(s) ?? null;

  // (left empty: the default again)
  const applyHost = () => {
    const h = host.trim() || S.CLUSTER;
    setHost(h);
    if (h !== cfg.host) spotsctl.setCfg({ host: h });
  };
  const applyRbnHost = () => {
    const h = rbnHost.trim() || S.RBN;
    setRbnHost(h);
    if (h !== cfg.rbnHost) spotsctl.setCfg({ rbnHost: h });
  };

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ spotsOpen: false })}>
      <section className="picker spots" role="dialog" aria-label="Spots">
        <header>
          <h2>Spots</h2>
          <span className="dim">{every.length} in all</span>
          <button className="btn" aria-label="Close" onClick={() => set({ spotsOpen: false })}>
            ✕
          </button>
        </header>
        <div className="spots-body">
          <section className="spots-src" aria-label="Sources">
            <div className="spots-row">
              <Toggle on={cfg.cluster} label="DX cluster" title="Follow a DX cluster (the server connects to it and logs in with your call)" onChange={(v) => spotsctl.setCfg({ cluster: v, host: host.trim() || S.CLUSTER })} />
              <input
                className={`spots-host ${hostOk || !host ? '' : 'bad'}`}
                value={host}
                placeholder={S.CLUSTER}
                aria-label="DX cluster host:port"
                spellCheck={false}
                autoCapitalize="off"
                onChange={(e) => setHost(e.target.value)}
                onBlur={applyHost}
                onKeyDown={(e) => e.key === 'Enter' && applyHost()}
              />
              <button className="btn spots-call" title="The cluster's login: the session's station (in the top bar): click to change" onClick={() => useStore.getState().set({ stationOpen: true })}>
                My call {call || '(not set)'}
              </button>
              <span className={`spots-state ${cluster.state}`} role="status">
                {cfg.cluster ? `${STATE_TEXT[cluster.state] ?? cluster.state}${cluster.text ? `: ${cluster.text}` : ''}` : ''}
              </span>
            </div>
            <div className="spots-row">
              <Toggle on={cfg.rbn} label="RBN" title="Follow the Reverse Beacon Network: CW, RTTY and FT8 skimmers' spots (the server connects and logs in with your call)" onChange={(v) => spotsctl.setCfg({ rbn: v, rbnHost: rbnHost.trim() || S.RBN })} />
              <input
                className={`spots-host ${rbnOk || !rbnHost ? '' : 'bad'}`}
                value={rbnHost}
                placeholder={S.RBN}
                aria-label="RBN host:port"
                spellCheck={false}
                autoCapitalize="off"
                onChange={(e) => setRbnHost(e.target.value)}
                onBlur={applyRbnHost}
                onKeyDown={(e) => e.key === 'Enter' && applyRbnHost()}
              />
              <label className="spots-rate" title="RBN spots taken a second at most, so a contest doesn't flood the panadapter (more wait for the next second)">
                <input type="number" min={1} max={100} value={cfg.rbnRate} aria-label="RBN spots a second" onChange={(e) => spotsctl.setCfg({ rbnRate: Math.max(1, Math.min(100, Math.round(Number(e.target.value) || S.RBN_RATE))) })} />
                spots/s
              </label>
              <span className={`spots-state ${rbn.state}`} role="status">
                {cfg.rbn ? `${STATE_TEXT[rbn.state] ?? rbn.state}${rbn.text ? `: ${rbn.text}` : ''}` : ''}
              </span>
            </div>
            <div className="spots-row">
              <Toggle on={cfg.pota} label="POTA" title="Parks on the Air activators (asked every 2 minutes)" onChange={(v) => spotsctl.setCfg({ pota: v })} />
              <Toggle on={cfg.sota} label="SOTA" title="Summits on the Air activators (asked every 3 minutes)" onChange={(v) => spotsctl.setCfg({ sota: v })} />
              <Toggle on={cfg.wwff} label="WWFF" title="World Wide Flora and Fauna activators, in nature reserves (asked every 2 minutes)" onChange={(v) => spotsctl.setCfg({ wwff: v })} />
              <Toggle on={cfg.psk} label="PSKReporter" title="Stations heard by others on the bands in view, the last 10 minutes (asked every 5 minutes a band)" onChange={(v) => spotsctl.setCfg({ psk: v })} />
              <Toggle
                on={cfg.freedv}
                label="FreeDV Reporter"
                title="FreeDV's stations on the air, from FreeDV Reporter (qso.freedv.org; the session's connection to it kept open meanwhile, the one the RADE panel shows): labelled at their frequency, those transmitting in red. Off, those transmitting are still labelled while a receiver is in RADE"
                onChange={(v) => spotsctl.setCfg({ freedv: v })}
              />
              <Toggle on={cfg.tci} label="Programs" title="Spots from programs through TCI (skimmers, loggers)" onChange={(v) => spotsctl.setCfg({ tci: v })} />
              <Toggle on={cfg.labels} label="Labels" title="Spot labels on the panadapters (click one to tune)" onChange={(v) => spotsctl.setCfg({ labels: v })} />
              <Toggle on={cfg.split} label="Split from spots" title="A click on a spot whose station listens elsewhere (UP 2, QSX 7205) sets split: another receiver transmits where it listens. Off: only tuned" onChange={(v) => spotsctl.setCfg({ split: v })} />
              {(['pota', 'sota', 'wwff', 'psk'] as const).map((k) => spotsctl.sourceOn(cfg, k) && err[k] ? <span key={k} className="spots-state closed">{err[k]!.includes(S.SOURCE_NAME[k]) ? '' : `${S.SOURCE_NAME[k]}: `}{err[k]}</span> : null)}
              {cfg.freedv && fdv && !fdv.connected && <span className="spots-state closed">FreeDV Reporter: {fdv.error || 'connecting…'}</span>}
            </div>
            <EibiRow full={full} />
            <WorkedRow />
            <SignalRows />
          </section>
          <Console full={full} />
          <FilterRow spots={every} />
          <div className="spots-row spots-scope" role="radiogroup" aria-label="Which spots">
            <button className={`btn ${scope === 'band' ? 'on' : ''}`} role="radio" aria-checked={scope === 'band'} onClick={() => setScope('band')}>
              Bands in view ({scope === 'band' ? shown.length : '…'})
            </button>
            <button className={`btn ${scope === 'all' ? 'on' : ''}`} role="radio" aria-checked={scope === 'all'} onClick={() => setScope('all')}>
              All ({spots.length})
            </button>
            <button className="btn" disabled={!every.length} onClick={() => useStore.setState({ spots: [] })} title="Clear the list (the sources fill it again)">
              Clear
            </button>
          </div>
          {shown.length === 0 ? (
            <p className="picker-empty">{spots.length ? 'None on these bands.' : every.length ? 'Every spot is hidden by the filters: Show all, above.' : 'No spots yet: switch a source on.'}</p>
          ) : (
            <ul className="spots-list" aria-label="Spots, by frequency">
              {shown.slice(0, 500).map((s) => (
                <li key={S.key(s)}>
                  <button className="spots-item" title={`${s.comment}${s.splitHz ? `\nListens on ${(s.splitHz / 1e3).toFixed(1)} kHz${cfg.split ? ': click to tune and set split' : ''}` : ''}${s.spotter ? ` (de ${s.spotter})` : ''}${worked(s) ? `\n${W.SPOT_WORKED_NAME[worked(s)!]}` : ''}`} onClick={() => spotsctl.tuneTo(s)}>
                    <span className="spots-f">{(s.hz / 1000).toFixed(1)}</span>
                    <span className="spots-c" style={worked(s) ? { color: cfg.workedColours[worked(s)!] } : undefined}>
                      {s.call}
                      {s.splitHz && <span className="spots-up">{splitText(s.hz, s.splitHz)}</span>}
                      <NeedMark s={s} />
                    </span>
                    <span className="spots-m">{s.mode}</span>
                    <span className={`spots-s src-${s.source}`}>{s.source === 'cluster' ? 'DX' : s.source === 'psk' ? 'PSK' : s.source.toUpperCase()}</span>
                    <span className="spots-a">{S.age(now - s.timeMs)}</span>
                    <span className="spots-t">{s.comment}</span>
                  </button>
                  {S.SOURCES.includes(s.source) && s.source !== 'eibi' && <WantStar call={s.call} />}
                  {S.SOURCES.includes(s.source) && s.source !== 'eibi' && cty.lookup(s.call) && (
                    <button className="btn spots-when" title={`Which bands are open to ${s.call}, and when`} aria-label={`When to work ${s.call}`} onClick={() => (set({ spotsOpen: false }), openFor(s.call))}>
                      When?
                    </button>
                  )}
                  {canRot && S.SOURCES.includes(s.source) && s.source !== 'eibi' && <PointSpot call={s.call} />}
                </li>
              ))}
            </ul>
          )}
        </div>
      </section>
    </div>
  );
}

/** The labels coloured by what the logbook in use has worked: on or off, the four colours, and what it counts. */
function WorkedRow() {
  const cfg = useStore((s) => s.spotCfg);
  const log = LB.useLog((l) => l.version);
  const book = LB.useLog((l) => LB.activeBook(l));
  const counts = useMemo(() => {
    const t = spotsctl.workedTable();
    return t ? { qsos: t.qsos, countries: t.by.size } : null;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [log, book, cfg.worked]);
  return (
    <div className="spots-row" aria-label="Worked colours">
      <Toggle
        on={cfg.worked}
        label="Worked colours"
        title="Colour the spots by what the logbook in use has worked: a country never worked, not on the spot's band, not in its mode (CW, phone or data; a spot naming none goes by the band plan) on the band, or worked there"
        onChange={(v) => spotsctl.setCfg({ worked: v })}
      />
      {W.SPOT_WORKED.map((k) => (
        <label key={k} className="spots-swatch" title={`${W.SPOT_WORKED_NAME[k]}: its colour`}>
          <input type="color" value={cfg.workedColours[k]} aria-label={`${W.SPOT_WORKED_NAME[k]} colour`} onChange={(e) => spotsctl.setCfg({ workedColours: { ...cfg.workedColours, [k]: e.target.value } })} />
          {W.SPOT_WORKED_NAME[k]}
        </label>
      ))}
      <button className="btn" title="The worked colours as they were first" disabled={W.SPOT_WORKED.every((k) => cfg.workedColours[k] === S.WORKED_COLOURS[k])} onClick={() => spotsctl.setCfg({ workedColours: S.WORKED_COLOURS })}>
        Default colours
      </button>
      {cfg.worked && <span className="spots-state">{book && counts ? `${book.name}: ${counts.qsos} QSOs, ${counts.countries} countries` : 'No logbook in use'}</span>}
    </div>
  );
}

/** EiBi's shortwave broadcast schedule: on or off, what the server holds, and a fetch now (signed in). */
function EibiRow({ full }: { full: boolean }) {
  const on = useStore((s) => s.spotCfg.eibi);
  const info = useStore((s) => s.eibiInfo);
  const err = useStore((s) => s.spotErr.eibi);
  const day = (ms: number) => new Date(ms).toISOString().slice(0, 10);
  return (
    <div className="spots-row" aria-label="EiBi">
      <Toggle
        on={on}
        label="EiBi"
        title="Shortwave broadcasters on the air now, from EiBi's schedule (eibispace.de; the server fetches it and keeps it a week): labelled in the panes up to 3 MHz wide and near the selected receiver, and in the list"
        onChange={(v) => spotsctl.setCfg({ eibi: v })}
      />
      {on && info && (
        <span className={`spots-state ${info.error || err ? 'closed' : ''}`} role="status">
          {info.fetching ? 'Fetching the schedule… ' : ''}
          {info.total ? `${info.total} broadcasts in the schedule, fetched ${day(info.fetchedMs)}, again ${day(info.nextMs)}` : info.fetching ? '' : 'No schedule yet'}
          {info.error ? ` · ${info.error}` : ''}
          {err ? ` · ${err}` : ''}
        </span>
      )}
      {on && full && (
        <button className="btn" title="Fetch the schedule again now" disabled={!!info?.fetching} onClick={() => void spotsctl.eibiRefresh()}>
          Fetch now
        </button>
      )}
    </div>
  );
}

/** The radio's signal scan: Voice spots and QRM markers in the panes, what voice is shown, smart spot filtering. */
function SignalRows() {
  const c = useStore((s) => s.spotCfg.sig);
  const voice = useStore((s) => s.spotCfg.voice);
  const put = (p: Partial<SG.SigCfg>) => spotsctl.setCfg({ sig: { ...c, ...p } });
  const range = (k: 'lifetimeS' | 'voiceLifetimeS' | 'qrmGateS' | 'minSnrDb' | 'smartOpacity' | 'smartDelayS' | 'smartMatchHz', label: string, lo: number, hi: number, step: number, unit: string, title: string, off = false) => (
    <label className="spots-swatch" title={title}>
      {label}
      <input type="range" className="spots-range" min={lo} max={hi} step={step} value={c[k]} disabled={off} aria-label={label} onChange={(e) => put({ [k]: Number(e.target.value) })} onDoubleClick={() => put({ [k]: SG.SIG_DEFAULTS[k] })} />
      <span className="spots-state">
        {c[k]}
        {unit}
      </span>
    </label>
  );
  return (
    <>
      <div className="spots-row" aria-label="Voice and QRM">
        <Toggle on={voice} label="Voice" title="Mark the voice the radio's signal scan hears (single sideband and AM, with its S-meter reading) in the panes: within the band plan's amateur bands, in what the radio's DDCs cover (its panes and receivers). A station spotted there carries a mark on its label instead" onChange={(v) => spotsctl.setCfg({ voice: v })} />
        <Toggle on={c.qrm} label="QRM" title="Mark carriers, wideband noise and steady signals that hold without a break for the QRM gate (narrow ones not in the digital and beacon segments, where data signals and beacons hold)" onChange={(v) => put({ qrm: v })} />
        <label className="spots-swatch" title="Voice spots' colour">
          <input type="color" value={c.colours.voice} aria-label="Voice spots' colour" onChange={(e) => put({ colours: { ...c.colours, voice: e.target.value } })} />
          Voice
        </label>
        <label className="spots-swatch" title="QRM markers' colour">
          <input type="color" value={c.colours.qrm} aria-label="QRM markers' colour" onChange={(e) => put({ colours: { ...c.colours, qrm: e.target.value } })} />
          QRM
        </label>
        <Toggle on={c.snap} label="Snap to step" title="A click on a Voice spot or QRM marker tunes to the nearest tuning step" onChange={(v) => put({ snap: v })} />
      </div>
      <div className="spots-row" aria-label="Voice and QRM settings">
        {range('minSnrDb', 'Min SNR', 0, 30, 1, ' dB', 'Voice shown only this far over the noise, at least, at its best in the last three minutes (double-click: 10 dB)')}
        {range('voiceLifetimeS', 'Voice stays', 30, 300, 10, ' s', 'How long voice stays marked and listed once last heard: through the other side of a QSO, unheard (double-click: 180 s)')}
        <Toggle on={c.phoneOnly} label="Phone only" title="Voice shown only in the band plan's phone segments (else anywhere in its amateur bands: voice is never looked for outside them)" onChange={(v) => put({ phoneOnly: v })} />
        {range('lifetimeS', 'QRM stays', 15, 300, 5, ' s', 'How long a QRM mark stays once the signal has gone (double-click: 60 s)', !c.qrm)}
        {range('qrmGateS', 'QRM gate', 3, 30, 1, ' s', 'How long a signal must hold without a break to be marked QRM (double-click: 6 s)')}
      </div>
      <div className="spots-row" aria-label="Smart spot filtering">
        <Toggle on={c.smart} label="Smart filtering" title="Dim voice spots with no voice heard near them, so the stations on the air stand out (CW and digital spots are left as they are). Uses the signal scan (run even with Voice spots off), so only where the radio's DDCs are" onChange={(v) => put({ smart: v })} />
        {range('smartOpacity', 'Dim', 0, 100, 5, '%', 'How far an unconfirmed spot is dimmed: 100 hides it (double-click: 80)', !c.smart)}
        {range('smartDelayS', 'Delay', 0, 120, 5, ' s', 'How long after turning it on before anything is dimmed, so the scan has time to fill (double-click: 30 s)', !c.smart)}
        {range('smartMatchHz', 'Within', 100, 5000, 100, ' Hz', 'How near voice must be to confirm a spot (double-click: 1000 Hz)', !c.smart)}
      </div>
    </>
  );
}

/** The DX cluster's or RBN's console: what it sends, the commands sent, a command line, the startup commands, and
 * (the cluster) posting a spot. Signed-in sessions only send. */
function Console({ full }: { full: boolean }) {
  const cfg = useStore((s) => s.spotCfg);
  const [which, setWhich] = useState<S.Telnet>('cluster');
  const lines = useStore((s) => s.clusterLines[which]);
  const state = useStore((s) => (which === 'rbn' ? s.rbnStatus : s.clusterStatus));
  const sel = useStore((s) => s.selectedRx);
  const [open, setOpen] = useState(false);
  const [cmd, setCmd] = useState('');
  const [editing, setEditing] = useState<string | null>(null);
  const [post, setPost] = useState<{ khz: string; call: string; remark: string } | null>(null);
  const out = useRef<HTMLPreElement>(null);
  useEffect(() => {
    const el = out.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [lines, open, which]);
  const on = which === 'rbn' ? cfg.rbn : cfg.cluster;
  const connected = on && state.state === 'connected';
  const send = () => {
    if (spotsctl.command(which, cmd)) setCmd('');
  };
  const startupKey = which === 'rbn' ? 'rbnStartup' : 'clusterStartup';
  const posted = () => {
    if (!post) return;
    const why = spotsctl.postSpot(Number(post.khz), post.call, post.remark);
    if (why) notify(why);
    else {
      notify(`Spot posted to the DX cluster: ${post.call.trim().toUpperCase()}`);
      setPost(null);
    }
  };
  return (
    <section className="spots-console" aria-label="Cluster console">
      <div className="spots-row">
        <button className={`btn ${open ? 'on' : ''}`} aria-expanded={open} onClick={() => setOpen(!open)} title="What the cluster sends, and commands to it">
          Console
        </button>
        {open && (
          <>
            <span className="spots-row" role="radiogroup" aria-label="Which console">
              {(['cluster', 'rbn'] as const).map((t) => (
                <button key={t} className={`btn ${which === t ? 'on' : ''}`} role="radio" aria-checked={which === t} onClick={() => (setWhich(t), setEditing(null))}>
                  {S.SOURCE_NAME[t]}
                </button>
              ))}
            </span>
            <button className="btn" title="Commands sent after each login, one a line (set/name, set/qth, accept/spot, set/skimmer...)" disabled={!full} onClick={() => setEditing(editing === null ? cfg[startupKey] : null)}>
              Startup commands…
            </button>
            {which === 'cluster' && (
              <button
                className={`btn ${post ? 'on' : ''}`}
                title="Post a spot to the DX cluster (as its DX command)"
                disabled={!full}
                onClick={() => setPost(post ? null : { khz: sel !== null ? (tune.dialOf(sel) / 1e3).toFixed(1) : '', call: '', remark: '' })}
              >
                Post a spot…
              </button>
            )}
            <button className="btn" disabled={!lines.length} onClick={() => useStore.setState({ clusterLines: { ...useStore.getState().clusterLines, [which]: [] } })}>
              Clear
            </button>
          </>
        )}
      </div>
      {open && (
        <>
          {editing !== null && (
            <div className="spots-startup">
              <textarea value={editing} rows={4} spellCheck={false} aria-label={`${S.SOURCE_NAME[which]} startup commands`} placeholder={which === 'rbn' ? 'set/skimmer\nset/nofilter' : 'set/name Your Name\nset/qth Your Town'} onChange={(e) => setEditing(e.target.value)} />
              <div className="spots-row">
                <button
                  className="btn"
                  onClick={() => {
                    spotsctl.setCfg({ [startupKey]: editing.slice(0, 2000) });
                    setEditing(null);
                  }}
                >
                  Save (sent at the next login)
                </button>
                <button className="btn" onClick={() => setEditing(null)}>
                  Cancel
                </button>
              </div>
            </div>
          )}
          {post && which === 'cluster' && (
            <div className="spots-row spots-post">
              <input value={post.khz} inputMode="decimal" aria-label="Frequency, kHz" placeholder="kHz" onChange={(e) => setPost({ ...post, khz: e.target.value })} />
              <input className="spots-postcall" value={post.call} aria-label="Callsign spotted" placeholder="Call" spellCheck={false} onChange={(e) => setPost({ ...post, call: e.target.value.toUpperCase() })} />
              <input className="spots-postremark" value={post.remark} aria-label="Comment" placeholder="Comment (optional)" maxLength={60} onChange={(e) => setPost({ ...post, remark: e.target.value })} onKeyDown={(e) => e.key === 'Enter' && posted()} />
              <button className="btn" disabled={!connected || !S.dxCommand(Number(post.khz), post.call, post.remark)} onClick={posted}>
                Post
              </button>
            </div>
          )}
          <pre ref={out} className="spots-out" aria-label={`${S.SOURCE_NAME[which]} console`} aria-live="off">
            {lines.length ? lines.join('\n') : on ? 'Nothing yet.' : `${S.SOURCE_NAME[which]} is off.`}
          </pre>
          {full ? (
            <div className="spots-row">
              <input
                className="spots-cmd"
                value={cmd}
                placeholder={which === 'rbn' ? 'sh/dx 20, set/skimmer…' : 'sh/dx 20, sh/wwv, set/filter…'}
                aria-label={`A command for ${S.SOURCE_NAME[which]}`}
                spellCheck={false}
                autoCapitalize="off"
                maxLength={240}
                onChange={(e) => setCmd(e.target.value)}
                onKeyDown={(e) => e.key === 'Enter' && send()}
              />
              <button className="btn" disabled={!connected || !S.cleanCommand(cmd)} onClick={send}>
                Send
              </button>
            </div>
          ) : (
            <p className="spots-state">Sign in to send commands or post spots.</p>
          )}
        </>
      )}
    </section>
  );
}

/** Point the rotator at a spot's country (its prefix's, from the country list). */
function PointSpot({ call }: { call: string }) {
  const e = cty.lookup(call);
  if (!e) return null;
  const b = rot.bearingTo(e);
  return (
    <button className="btn spots-rot" title={b === null ? 'Set your locator to point the rotator' : `Turn the rotator to ${Math.round(b)}° (${e.name})`} aria-label={`Point the rotator at ${call}`} disabled={b === null} onClick={() => void rot.pointAt(e, `${call} (${e.name})`)}>
      ⇧
    </button>
  );
}
