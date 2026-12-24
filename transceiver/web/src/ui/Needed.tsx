// The Needed panel: what the logbook still needs (countries, CQ zones, US states, squares; not worked or not confirmed,
// on the band or in the mode) that somebody on the air now would fill, the likeliest first, each with why it's needed
// and what says it can be worked. A click tunes to it.

import { useEffect, useRef, useState } from 'react';
import * as cty from '../engine/cty';
import * as hearrun from '../engine/hearrun';
import * as LB from '../engine/logbook';
import * as N from '../engine/needed';
import * as P from '../engine/prefs';
import * as Q from '../engine/qrz';
import * as states from '../engine/states';
import type { ModeGroup } from '../engine/worked';
import { useStore } from '../store';
import { stationMenu } from './FtCells';
import * as ctl from './needctl';
import { openLookup } from './Qrz';
import { useRowMenu } from './RowMenu';
import * as spotsctl from './spotsctl';

/** Worked out again this often. */
const EVERY_MS = 5000;
const PAGE = 12;

export function NeededPanel() {
  const [cfg, setCfg] = useState(() => P.get('needed'));
  const [now, setNow] = useState(() => Date.now());
  const [shown, setShown] = useState(PAGE);
  const [open, setOpen] = useState<string | null>(null);
  const [tuned, setTuned] = useState('');
  const [on, setOn] = useState(false);
  const version = LB.useLog((s) => s.version);
  const books = LB.useLog((s) => s.books.length);
  const spotCfg = useStore((s) => s.spotCfg);
  const account = Q.useQrz((s) => s.account);
  const order = useRef<string[]>([]);
  const menu = useRowMenu();
  const tick = () => setNow(Date.now());
  useEffect(() => {
    const t = window.setInterval(tick, EVERY_MS);
    const offs = [cty.onReady(tick), states.onFound(tick), hearrun.want()];
    void Q.loadAccount();
    return () => {
      window.clearInterval(t);
      for (const f of offs) f();
    };
  }, []);
  useEffect(tick, [version, cfg]);

  const set = (p: Partial<N.NeededCfg>) => {
    const c = { ...cfg, ...p };
    P.put('needed', c);
    order.current = [];
    setShown(PAGE);
    setOpen(null);
    setCfg(c);
  };
  const r = ctl.neededNow(cfg, now);
  // (the order holds still while the pointer or the keys are on it, so a click lands on what was aimed at)
  const rows = r ? (on ? N.steady(order.current, r.needs) : r.needs) : [];
  order.current = rows.map((n) => n.key);

  const unknown = r?.unknown ?? [];
  const asks = cfg.what === 'state' ? unknown.join(' ') : '';
  useEffect(() => {
    if (asks) states.want(asks.split(' '));
  }, [asks, account]);

  const go = (s: N.Station) => {
    setTuned(`${s.call}|${s.hz}`);
    ctl.tuneTo(s);
  };
  const noSpots = !spotCfg.cluster && !spotCfg.rbn && !spotCfg.pota && !spotCfg.psk;
  const what = N.WHAT_NAME[cfg.what].toLowerCase();
  return (
    <section className="rxp need" aria-label="Needed">
      <div className="need-set">
        <select aria-label="What's needed" value={cfg.what} onChange={(e) => set({ what: e.target.value as N.What })}>
          {(Object.keys(N.WHAT_NAME) as N.What[]).map((w) => (
            <option key={w} value={w}>
              {N.WHAT_NAME[w]}
            </option>
          ))}
        </select>
        <select aria-label="Not yet" value={cfg.until} onChange={(e) => set({ until: e.target.value as N.Until })}>
          <option value="worked">not worked</option>
          <option value="confirmed">not confirmed</option>
        </select>
        <select aria-label="Where" value={cfg.per} onChange={(e) => set({ per: e.target.value as N.Per })}>
          <option value="any">at all</option>
          <option value="band">on the band</option>
          <option value="mode">in the mode</option>
          <option value="slot">on the band in the mode</option>
        </select>
        <span className="need-modes" role="group" aria-label="Modes">
          {(['CW', 'PHONE', 'DATA'] as ModeGroup[]).map((m) => {
            const has = cfg.modes.includes(m);
            const last = has && cfg.modes.length === 1;
            return (
              <button key={m} type="button" className={`btn ${has ? 'on' : ''}`} aria-pressed={has} disabled={last} onClick={() => set({ modes: has ? cfg.modes.filter((x) => x !== m) : [...cfg.modes, m] })}>
                {N.GROUP_NAME[m]}
              </button>
            );
          })}
        </span>
      </div>
      {!r && <p className="dim need-note">{books ? 'Reading the logbook…' : 'No logbook yet: open Log and log or import your QSOs, and this lists who on the air you need.'}</p>}
      {r && !rows.length && (
        <p className="dim need-note">
          {r.stations
            ? `Nobody you need among the ${r.stations} stations on the air now.`
            : `Stations that would fill a gap in your ${what} show here as they're spotted or decoded.`}
        </p>
      )}
      {r && noSpots && (
        <p className="need-note">
          <span className="dim">No spots are on, so only what you decode counts. </span>
          <button className="btn" onClick={() => spotsctl.setCfg({ cluster: true })}>
            Turn on the DX cluster
          </button>
        </p>
      )}
      {cfg.what === 'state' && unknown.length > 0 && (
        <p className="need-note">
          <span className="dim">
            {unknown.length} US station{unknown.length === 1 ? "'s state isn't" : "s' states aren't"} known{Q.ready(account) ? ': asking QRZ.com' : '. '}
          </span>
          {!Q.ready(account) && (
            <button className="btn" onClick={() => openLookup()}>
              Set up QRZ.com lookups
            </button>
          )}
        </p>
      )}
      <div
        className="need-list"
        onPointerEnter={(e) => e.pointerType === 'mouse' && setOn(true)}
        onPointerLeave={() => setOn(false)}
        onFocus={() => setOn(true)}
        onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && setOn(false)}
      >
        {rows.slice(0, shown).map((n) => (
          <div key={n.key} className="need-item">
            {n.stations.slice(0, open === n.key ? undefined : 1).map((s, i) => (
              <button
                key={s.call + s.hz}
                type="button"
                className={`need-row ${i ? 'more' : ''} ${tuned === `${s.call}|${s.hz}` ? 'tuned' : ''}`}
                title={`${N.whyText(n.why, cfg.what, n.value, n.band, n.group, cfg.per)}\nClick: tune to it`}
                onClick={() => go(s)}
                {...menu.on(s.call, () => [{ text: `Tune to ${s.call}`, run: () => go(s) }, ...stationMenu(s.call)])}
              >
                <span className="need-line">
                  <b className="need-call">{s.call}</b>
                  <span className="need-at">
                    {(s.hz / 1e6).toFixed(3)} {s.mode}
                  </span>
                  {i === 0 && (
                    <span className="need-what">
                      {cty.flag(n.iso2) && <span className="flag">{cty.flag(n.iso2)}</span>}
                      <span className={`wk need-${n.why}`}>{N.whyBadge(n.why, n.band, n.group)}</span>
                    </span>
                  )}
                </span>
                {i === 0 && <span className="need-why">{N.whyText(n.why, cfg.what, n.value, n.band, n.group, cfg.per)}</span>}
                <span className="need-ev">{N.evidenceOf(s, now).join(' · ')}</span>
              </button>
            ))}
            {n.stations.length > 1 && (
              <button type="button" className="need-more" aria-expanded={open === n.key} onClick={() => setOpen(open === n.key ? null : n.key)}>
                {open === n.key ? 'Fewer' : `${n.stations.length - 1} more on the air`}
              </button>
            )}
          </div>
        ))}
      </div>
      {rows.length > shown && (
        <button className="btn" onClick={() => setShown(shown + PAGE)}>
          Show more ({rows.length - shown})
        </button>
      )}
      {menu.menu}
    </section>
  );
}
