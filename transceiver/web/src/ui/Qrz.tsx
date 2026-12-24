// Callsign lookups: the Lookup button (the top bar), the note when nothing is set to ask, the lookup window (its own
// window, drawn by the main window as the decoders' are), and the sources' part of the Radios window. Everything
// comes from the server (engine/qrz.ts): the page never asks QRZ.com or the others itself.

import { useEffect, useRef, useState } from 'react';
import L from 'leaflet';
import type { LatLon } from '../engine/maidenhead';
import { toLatLon } from '../engine/maidenhead';
import { useStore } from '../store';
import * as Q from '../engine/qrz';
import * as P from '../engine/prefs';
import * as windows from '../engine/windows';
import { useLeaflet } from './leafmap';
import { useStation } from '../engine/station';
import * as cty from '../engine/cty';
import * as rot from './rotctl';
import { showPlace } from './openctl';

/** The lookup window opened (or brought forward), with `call` looked up; without an account, the note saying how
 * to set one. */
export function openLookup(call?: string): void {
  const st = Q.useQrz.getState();
  if (!Q.ready(st.account)) {
    Q.useQrz.setState({ need: true });
    return;
  }
  if (!windows.open(Q.WIN, { size: { w: 560, h: 760 }, at: P.get('qrzWin'), onMoved: (g) => P.put('qrzWin', g) })) return;
  if (call) void Q.lookup(call);
}

/** The top bar's button: dimmed without an account (a click then says how to set one). */
export function LookupButton() {
  const account = Q.useQrz((s) => s.account);
  useEffect(() => void Q.loadAccount(), []);
  const ok = Q.ready(account);
  return (
    <button
      className={`btn lookup-btn ${ok ? '' : 'dim'}`}
      title={ok ? 'Look up a call (its own window; while it’s open, a call clicked anywhere is looked up too)' : 'Callsign lookup: set where first (in Radios)'}
      onClick={() => openLookup()}
    >
      Lookup
    </button>
  );
}

/** Radios opened at where calls are looked up. */
function openSources(): void {
  Q.useQrz.setState({ need: false });
  useStore.getState().set({ pickerOpen: true });
  // (drawn first: then in view, at its first box)
  setTimeout(() => {
    const el = document.getElementById('lookups');
    el?.scrollIntoView?.({ block: 'start' });
    el?.querySelector('input')?.focus();
  }, 50);
}

/** The note: every source is off, or wants an account. */
export function QrzNeed() {
  const need = Q.useQrz((s) => s.need);
  useEffect(() => {
    if (!need) return;
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && Q.useQrz.setState({ need: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [need]);
  if (!need) return null;
  const close = () => Q.useQrz.setState({ need: false });
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && close()}>
      <section className="picker qrz-need" role="dialog" aria-label="Callsign lookup">
        <header>
          <h2>Callsign lookup</h2>
        </header>
        <div className="picker-section">
          <p>
            There is nowhere to look calls up yet: switch callook.info on (US calls), or give your QRZ.com or HamQTH account. The server keeps it, and the password is never shown again.
          </p>
          <div className="picker-line">
            <button
              className="btn primary"
              autoFocus
              onClick={openSources}
            >
              Set it up
            </button>
            <button className="btn" onClick={close}>
              Cancel
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}

/** The lookup window's page. */
export function QrzWindow() {
  const current = Q.useQrz((s) => s.current);
  const history = Q.useQrz((s) => s.history);
  const station = useStation();
  const [typed, setTyped] = useState('');
  const [, redraw] = useState(0);
  const [big, setBig] = useState(false);
  // (the country table, fetched on first use: the flag once it's in)
  useEffect(() => {
    const stop = cty.onReady(() => redraw((n) => n + 1));
    return () => void stop();
  }, []);
  const go = (fresh = false) => {
    const c = typed.trim() || current?.call || '';
    if (c) void Q.lookup(c, fresh);
    setTyped('');
  };
  const [map, setMap] = useState(() => P.get('qrzMap'));
  const f = current?.state === 'found' ? current.found : undefined;
  const r = f?.record ?? {};
  const source = f?.source ?? 'qrz';
  const there = f ? Q.whereIs(r) : null;
  const call = r.call ?? current?.call ?? '';
  const l = f ? Q.layout(r, station.locator) : null;
  const e = call ? cty.lookup(call) : null;
  // (another call looked up: its picture not shown large)
  useEffect(() => setBig(false), [call]);
  return (
    <div className="qrzwin">
      <form
        className="qrz-bar"
        onSubmit={(ev) => {
          ev.preventDefault();
          go();
        }}
      >
        <input
          value={typed}
          placeholder="A call to look up"
          aria-label="Call to look up"
          spellCheck={false}
          autoCapitalize="characters"
          autoFocus={windows.available() || !current}
          onChange={(ev) => setTyped(ev.target.value.toUpperCase().replace(/[^A-Z0-9/]/g, ''))}
        />
        <button className="btn primary" type="submit" disabled={!typed.trim()}>
          Look up
        </button>
        <button className="btn" type="button" disabled={!current || current.state === 'loading'} title="Ask again (not what the server kept)" onClick={() => go(true)}>
          Refresh
        </button>
      </form>
      {!current && <p className="dim qrz-empty">Type a call, or click one in a decoder or the spots while this window is open.</p>}
      {current?.state === 'loading' && <p className="dim qrz-empty">Looking up {current.call}…</p>}
      {current?.state === 'none' && (
        <p className="qrz-empty">
          {(current.asked ?? ['QRZ.com']).join(' and ')} {(current.asked?.length ?? 1) > 1 ? 'have' : 'has'} no {current.call}.
        </p>
      )}
      {current?.state === 'error' && (
        <p className="dec-warn qrz-empty">
          {current.error}{' '}
          {/Radios/.test(current.error ?? '') && (
            <button className="btn" type="button" onClick={openSources}>
              Set it up
            </button>
          )}
        </p>
      )}
      {f && l && (
        <article className="qrz-card">
          <div className="qrz-head">
            {f.image && (
              <button type="button" className="qrz-photo-btn" title="Click: a larger view" onClick={() => setBig(true)}>
                <img className="qrz-photo" src={Q.imageUrl(call, f.at_ms, source)} alt={`${call}’s picture`} />
              </button>
            )}
            {f.image && big && <PhotoModal src={Q.imageUrl(call, f.at_ms, source)} call={call} onClose={() => setBig(false)} />}
            <div>
              <h1>
                {e && <span className="flag">{cty.flag(e.iso2)}</span>} {call}
              </h1>
              {l.name && <div className="qrz-name">{l.name}</div>}
              {l.address.map((a, i) => (
                <div key={i} className="qrz-addr">
                  {a}
                </div>
              ))}
            </div>
          </div>
          {f.note && <p className="dec-warn">{f.note}</p>}
          {there && (
            <button type="button" className="btn qrz-rot" title={`Which bands are open to ${call} now, and when the others open`} onClick={() => showPlace({ label: call, where: there, source: 'QRZ.com', flag: e?.iso2 })}>
              When to work them
            </button>
          )}
          {there && <PointRotator at={there} what={call} />}
          <dl className="qrz-rows">
            {l.rows.map((x) => (
              <div key={x.label}>
                <dt>{x.label}</dt>
                <dd>
                  {x.href ? (
                    <a href={x.href} target="_blank" rel="noreferrer noopener">
                      {x.value}
                    </a>
                  ) : (
                    x.value
                  )}
                </dd>
              </div>
            ))}
          </dl>
          <p className="dim qrz-foot">
            {source === 'hamqth' ? 'Data provided by HamQTH.com' : `From ${Q.SOURCES[source].name}`}, {Q.age(f.at_ms)} ·{' '}
            <a href={Q.SOURCES[source].page(call)} target="_blank" rel="noreferrer noopener">
              {call} on {Q.SOURCES[source].name}
            </a>
          </p>
        </article>
      )}
      {history.length > 1 && (
        <nav className="qrz-history" aria-label="Looked up before">
          {history.slice(1, 20).map((c) => (
            <button key={c} className="btn" onClick={() => void Q.lookup(c)}>
              {c}
            </button>
          ))}
        </nav>
      )}
      {f && there && (
        <div className="qrz-map-wrap">
          <label className="dec-check" title="A map of where they are, and the path from here (its tiles come from the internet: OpenStreetMap's)">
            <input
              type="checkbox"
              checked={map}
              onChange={(ev) => {
                setMap(ev.target.checked);
                P.put('qrzMap', ev.target.checked);
              }}
            />
            Map
          </label>
          {map && <QrzMap there={there} here={toLatLon(station.locator)} call={call} me={station.call} />}
        </div>
      )}
    </div>
  );
}

/** Where calls are looked up, in Radios: each source in the order they're asked, asked or not, with its account. */
export function Lookups() {
  const account = Q.useQrz((s) => s.account);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => void Q.loadAccount(), []);
  if (!account?.sources) return null; // (not for those who may only listen)
  const list = account.sources;
  const save = async (next: Q.Source[]) => {
    const e = await Q.saveOrder(next);
    setErr(e && `Not saved: ${e}`);
  };
  const move = (i: number, by: number) => {
    const next = [...list];
    [next[i], next[i + by]] = [next[i + by]!, next[i]!];
    void save(next);
  };
  return (
    <section className="picker-section" id="lookups">
      <h3>Callsign lookup</h3>
      <p>Names, places and locators for the Lookup button and the log. Asked from the top; the next is asked when one hasn’t the call.</p>
      <ol className="lookups">
        {list.map((s, i) => (
          <li key={s.key}>
            <div className="picker-line">
              <label className="dec-check">
                <input type="checkbox" checked={s.on} onChange={(ev) => void save(list.map((x) => (x.key === s.key ? { ...x, on: ev.target.checked } : x)))} />
                <b>{Q.SOURCES[s.key].name}</b>
              </label>
              <span className={s.on && s.able ? 'ok-text' : 'dim'}>{!s.on ? 'not asked' : s.key === 'callook' ? 'on' : s.able ? `account ${s.user}` : 'needs an account'}</span>
              <span className="lookups-move">
                <button className="btn" disabled={i === 0} aria-label={`Ask ${Q.SOURCES[s.key].name} earlier`} title="Earlier" onClick={() => move(i, -1)}>
                  ↑
                </button>
                <button className="btn" disabled={i === list.length - 1} aria-label={`Ask ${Q.SOURCES[s.key].name} later`} title="Later" onClick={() => move(i, 1)}>
                  ↓
                </button>
              </span>
            </div>
            <p>
              {Q.SOURCES[s.key].about}
              {s.key === 'hamqth' && !s.user && (
                <>
                  {' '}
                  <a href="https://www.hamqth.com/" target="_blank" rel="noreferrer noopener">
                    Make one at hamqth.com
                  </a>
                </>
              )}
            </p>
            {s.key !== 'callook' && s.on && <SourceAccount s={s} />}
          </li>
        ))}
      </ol>
      {err && <p className="dec-warn">{err}</p>}
    </section>
  );
}

/** A source's account: the user name, a password (never shown again once kept), Save, Test, Remove. */
function SourceAccount({ s }: { s: Q.Source }) {
  const [user, setUser] = useState<string | null>(null);
  const [pw, setPw] = useState('');
  const [show, setShow] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const name = Q.SOURCES[s.key].name;
  const u = user ?? s.user;
  const save = async (nu: string, np: string) => {
    const e = await Q.saveAccount(nu, np, s.key);
    setResult(e ? { ok: false, text: `Not saved: ${e}` } : nu ? { ok: true, text: 'Saved' } : { ok: true, text: 'Removed' });
    if (!e) {
      setUser(null);
      setPw('');
    }
  };
  const test = async () => {
    setBusy(true);
    setResult(null);
    const t = await Q.testAccount(u.trim(), pw, s.key);
    setBusy(false);
    const more = [Q.subscription(t.sub_exp), t.count && `${t.count} lookups today`].filter(Boolean).join(' · ');
    setResult(t.ok ? { ok: true, text: `Signed in${more ? `: ${more}` : ''}` } : { ok: false, text: `Not signed in: ${t.error ?? 'no reason given'}` });
  };
  const key = s.key === 'hamqth' ? ' or API key' : '';
  return (
    <>
      <form
        className="picker-line"
        onSubmit={(ev) => {
          ev.preventDefault();
          if (u.trim()) void save(u.trim(), pw);
        }}
      >
        <input value={u} placeholder={s.key === 'hamqth' ? 'Callsign' : 'User name'} aria-label={`${name} user name`} autoComplete="off" spellCheck={false} onChange={(ev) => setUser(ev.target.value)} />
        <input
          type={show ? 'text' : 'password'}
          value={pw}
          autoComplete="new-password"
          placeholder={s.passwordSet && u.trim().toLowerCase() === s.user.toLowerCase() ? 'Password kept (type to change)' : s.key === 'hamqth' ? 'Password or key' : 'Password'}
          aria-label={`${name} password${key}`}
          onChange={(ev) => setPw(ev.target.value)}
        />
        <button className="btn" type="button" onClick={() => setShow(!show)} aria-pressed={show}>
          {show ? 'Hide' : 'Show'}
        </button>
        <button className="btn primary" type="submit" disabled={!u.trim() || (u.trim() === s.user && !pw)}>
          Save
        </button>
        <button className="btn" type="button" disabled={busy || !u.trim() || (!pw && !s.passwordSet)} title={`Sign in to ${name} with these (what’s typed, else what’s kept), keeping nothing`} onClick={() => void test()}>
          {busy ? 'Testing…' : 'Test'}
        </button>
        {s.user && (
          <button className="btn" type="button" title="Forget the account" onClick={() => void save('', '')}>
            Remove
          </button>
        )}
      </form>
      {result && (
        <p className={result.ok ? 'ok-text' : 'dec-warn'} role="status">
          {result.text}
        </p>
      )}
    </>
  );
}

/** The map: a dark OpenStreetMap, them, us (our locator) and the great circle between (leafmap.ts: drawn by the main
 * window into the lookup window, the window's moves passed on to it, its resizes followed). */
export function QrzMap({ there, here, call, me }: { there: LatLon; here: LatLon | null; call: string; me: string }) {
  const box = useRef<HTMLDivElement>(null);
  const map = useLeaflet(box);
  const marks = useRef<L.LayerGroup | null>(null);
  useEffect(() => {
    if (!map) return;
    marks.current = L.layerGroup().addTo(map);
    return () => void (marks.current = null);
  }, [map]);
  useEffect(() => {
    const m = map;
    const g = marks.current;
    if (!m || !g) return;
    g.clearLayers();
    const them = L.circleMarker([there.lat, there.lon], { radius: 7, color: '#0b0d0f', weight: 2, fillColor: '#e86fb0', fillOpacity: 1 }).bindTooltip(call, { permanent: true, direction: 'top', className: 'qrz-tip' });
    g.addLayer(them);
    if (here) {
      const path = Q.greatCircle(here, there);
      g.addLayer(L.polyline(path, { color: '#e86fb0', weight: 2, opacity: 0.8, dashArray: '6 6' }));
      g.addLayer(L.circleMarker([here.lat, here.lon], { radius: 5, color: '#0b0d0f', weight: 2, fillColor: '#6aa9ff', fillOpacity: 1 }).bindTooltip(me || 'You', { direction: 'top', className: 'qrz-tip' }));
      // (both in view; them in the copy of the world the path reaches)
      const end = path[path.length - 1]!;
      g.removeLayer(them);
      g.addLayer(L.circleMarker(end, them.options).bindTooltip(call, { permanent: true, direction: 'top', className: 'qrz-tip' }));
      m.fitBounds(L.latLngBounds(path), { padding: [30, 30], maxZoom: 8 });
    } else {
      m.setView([there.lat, there.lon], 6);
    }
  }, [map, there.lat, there.lon, here?.lat, here?.lon, call, me]);
  return <div ref={box} className="qrz-map" aria-label={`A map: ${call}${here ? ', and the path from here' : ''}`} />;
}

/** A station's picture, large, over the window: × (or Esc, or a click beside it) closes it. */
function PhotoModal({ src, call, onClose }: { src: string; call: string; onClose: () => void }) {
  const box = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const el = box.current;
    const w = el?.ownerDocument.defaultView;
    if (!el || !w) return;
    el.focus();
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        close.current();
      }
    };
    w.addEventListener('keydown', key, true);
    return () => w.removeEventListener('keydown', key, true);
  }, []);
  return (
    <div ref={box} className="qrz-modal" role="dialog" aria-modal="true" aria-label={`${call}’s picture`} tabIndex={-1} onClick={(e) => e.target === e.currentTarget && onClose()}>
      <figure>
        <img src={src} alt={`${call}’s picture`} />
        <figcaption>{call}</figcaption>
        <button type="button" className="qrz-modal-x" aria-label="Close" title="Close (Esc)" onClick={onClose}>
          ×
        </button>
      </figure>
    </div>
  );
}

/** Point the rotator at them (signed in, the rotator connected, a locator set for the station). */
function PointRotator({ at, what }: { at: { lat: number; lon: number }; what: string }) {
  const can = useStore((s) => s.access === 'full' && !!s.rotator?.connected);
  if (!can) return null;
  const b = rot.bearingTo(at);
  return (
    <button type="button" className="btn qrz-rot" disabled={b === null} title={b === null ? 'Set your locator (the station, in the top bar) to point the rotator' : `Turn the rotator to ${Math.round(b)}°`} onClick={() => void rot.pointAt(at, what)}>
      ⇧ Point the rotator{b === null ? '' : ` ${Math.round(b)}°`}
    </button>
  );
}
