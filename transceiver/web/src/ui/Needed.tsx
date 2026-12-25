// The Needed panel: what the logbook still needs (countries, CQ zones, US states, squares; not worked or not confirmed,
// on the band or in the mode) that somebody on the air now would fill, the likeliest few, each with why it's needed and
// what says it can be worked. "All…" opens the window with every one, by band or by a word, and all that can be asked
// for. A click on a station tunes to it.

import { useEffect, useMemo, useRef, useState } from 'react';
import { create } from 'zustand';
import * as cty from '../engine/cty';
import * as hearrun from '../engine/hearrun';
import * as LB from '../engine/logbook';
import { STRIP } from '../engine/logfields';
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
/** Rows in the panel, which stays this short: the window has them all. */
const ROWS = 5;
/** The window's, before "Show more". */
const PAGE = 50;
const BANDS = [...STRIP, '2m', '70cm'];

/** (`ver`: the settings changed, here or in the other of the two) */
const useNeed = create<{ open: boolean; ver: number; tuned: string }>(() => ({ open: false, ver: 0, tuned: '' }));
export const openNeeded = (open = true) => useNeed.setState({ open });

function setCfg(p: Partial<N.NeededCfg>): void {
  P.put('needed', { ...P.get('needed'), ...p });
  useNeed.setState((s) => ({ ver: s.ver + 1 }));
}

/** What's needed now, kept up; the same for the panel and the window. */
function useNeeded() {
  const ver = useNeed((s) => s.ver);
  const cfg = useMemo(() => P.get('needed'), [ver]);
  const [now, setNow] = useState(() => Date.now());
  const version = LB.useLog((s) => s.version);
  const account = Q.useQrz((s) => s.account);
  useEffect(() => {
    const tick = () => setNow(Date.now());
    const t = window.setInterval(tick, EVERY_MS);
    const offs = [cty.onReady(tick), states.onFound(tick), hearrun.want()];
    void Q.loadAccount();
    return () => {
      window.clearInterval(t);
      for (const f of offs) f();
    };
  }, []);
  useEffect(() => setNow(Date.now()), [version, cfg]);
  const r = ctl.neededNow(cfg, now);
  const asks = cfg.what === 'state' ? (r?.unknown ?? []).join(' ') : '';
  useEffect(() => {
    if (asks) states.want(asks.split(' '));
  }, [asks, account]);
  return { cfg, now, r, account };
}

/** The rows in an order that holds still while the pointer or the keys are on them, so a click lands on what was aimed
 *  at; and what the list listens to for that. */
function useSteady(needs: readonly N.Need[], cfg: N.NeededCfg) {
  const [on, setOn] = useState(false);
  const order = useRef<{ keys: string[]; cfg: N.NeededCfg | null }>({ keys: [], cfg: null });
  const rows = on && order.current.cfg === cfg ? N.steady(order.current.keys, needs) : [...needs];
  order.current = { keys: rows.map((n) => n.key), cfg };
  return {
    rows,
    hold: {
      onPointerEnter: (e: React.PointerEvent) => e.pointerType === 'mouse' && setOn(true),
      onPointerLeave: () => setOn(false),
      onFocus: () => setOn(true),
      onBlur: (e: React.FocusEvent) => !e.currentTarget.contains(e.relatedTarget) && setOn(false),
    },
  };
}

function What({ cfg }: { cfg: N.NeededCfg }) {
  return (
    <select aria-label="What's needed" value={cfg.what} onChange={(e) => setCfg({ what: e.target.value as N.What })}>
      {(Object.keys(N.WHAT_NAME) as N.What[]).map((w) => (
        <option key={w} value={w}>
          {N.WHAT_NAME[w]}
        </option>
      ))}
    </select>
  );
}

/** What there is to say besides the list: no logbook, nobody needed, no spots, states not known. */
export function Notes({ cfg, r, account, listed }: { cfg: N.NeededCfg; r: N.Result | null; account: ReturnType<typeof Q.useQrz.getState>['account']; listed: number }) {
  const books = LB.useLog((s) => s.books.length);
  const spotCfg = useStore((s) => s.spotCfg);
  const noSpots = !spotCfg.cluster && !spotCfg.rbn && !spotCfg.pota && !spotCfg.psk;
  const unknown = cfg.what === 'state' ? (r?.unknown.length ?? 0) : 0;
  if (!r) return <p className="dim need-note">{books ? 'Reading the logbook…' : 'No logbook yet: open Log and log or import your QSOs, and this lists who on the air you need.'}</p>;
  return (
    <>
      {!listed && (
        <p className="dim need-note">
          {r.stations
            ? `Nobody you need among the ${r.stations} stations on the air now.`
            : `Stations that would fill a gap in your ${N.WHAT_NAME[cfg.what].toLowerCase()} show here as they're spotted or decoded.`}
        </p>
      )}
      {noSpots && (
        <p className="need-note">
          <span className="dim">No spots are on, so only what you decode counts. </span>
          <button className="btn" onClick={() => spotsctl.setCfg({ cluster: true })}>
            Turn on the DX cluster
          </button>
        </p>
      )}
      {unknown > 0 && (
        <p className="need-note">
          <span className="dim">
            {unknown} US station{unknown === 1 ? "'s state isn't" : "s' states aren't"} known{Q.ready(account) ? ': asking QRZ.com' : '. '}
          </span>
          {!Q.ready(account) && (
            <button className="btn" onClick={() => openLookup()}>
              Set up QRZ.com lookups
            </button>
          )}
        </p>
      )}
    </>
  );
}

/** One station: its call, where it is, what it would fill and why, and what says it can be worked. `more`: another for
 *  the same need, under its first. */
export function Row({ n, s, cfg, now, more = false, others = 0, menu, done }: { n: N.Need; s: N.Station; cfg: N.NeededCfg; now: number; more?: boolean; others?: number; menu: ReturnType<typeof useRowMenu>; done?: () => void }) {
  const tuned = useNeed((x) => x.tuned === `${s.call}|${s.hz}`);
  const why = N.whyText(n.why, cfg.what, n.value, n.band, n.group, cfg.per);
  const ev = N.evidenceOf(s, now).join(' · ');
  const go = () => {
    useNeed.setState({ tuned: `${s.call}|${s.hz}` });
    ctl.tuneTo(s);
    done?.();
  };
  return (
    <button
      type="button"
      className={`need-row ${more ? 'more' : ''} ${tuned ? 'tuned' : ''}`}
      title={[why, ev, others ? `${others} more on the air for it: All… lists them` : '', 'Click: tune to it'].filter(Boolean).join('\n')}
      onClick={go}
      {...menu.on(s.call, () => [{ text: `Tune to ${s.call}`, run: go }, ...stationMenu(s.call)])}
    >
      <span className="need-call">
        {s.call}
        {others > 0 && <em>+{others}</em>}
      </span>
      <span className="need-at">
        {(s.hz / 1e6).toFixed(3)} {s.mode}
      </span>
      <span className="need-what">
        {!more && cty.flag(n.iso2) && <span className="flag">{cty.flag(n.iso2)}</span>}
        {!more && <span className={`wk need-${n.why}`}>{N.whyBadge(n.why, n.band, n.group)}</span>}
      </span>
      <span className="need-text">
        {!more && <span className="need-why">{why}</span>}
        <span className="need-ev">{ev}</span>
      </span>
    </button>
  );
}

export function NeededPanel() {
  const { cfg, now, r, account } = useNeeded();
  const { rows, hold } = useSteady(r?.needs ?? [], cfg);
  const menu = useRowMenu();
  return (
    <section className="rxp need" aria-label="Needed">
      <div className="need-set">
        <What cfg={cfg} />
        <button type="button" className="need-sum" title={`${N.WHAT_NAME[cfg.what]} ${N.cfgText(cfg)}: change what's looked for`} onClick={() => openNeeded()}>
          {N.cfgText(cfg)}
        </button>
      </div>
      <Notes cfg={cfg} r={r} account={account} listed={rows.length} />
      {rows.length > 0 && (
        <div className="need-list" {...hold}>
          {rows.slice(0, ROWS).map((n) => (
            <Row key={n.key} n={n} s={n.stations[0]!} cfg={cfg} now={now} others={n.stations.length - 1} menu={menu} />
          ))}
        </div>
      )}
      <div className="need-foot">
        <span className="dim">{rows.length > ROWS ? `The likeliest ${ROWS} of ${rows.length}` : ''}</span>
        <button className="btn" title="Every one on the air now, by band or by call, and what's looked for" onClick={() => openNeeded()}>
          All…
        </button>
      </div>
      {menu.menu}
    </section>
  );
}

/** The window: every one needed on the air now, and all the settings. */
export function NeededDialog() {
  return useNeed((s) => s.open) ? <Dialog /> : null;
}

function Dialog() {
  const { cfg, now, r, account } = useNeeded();
  const [band, setBand] = useState('');
  const [words, setWords] = useState('');
  const [shown, setShown] = useState(PAGE);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const menu = useRowMenu();
  const close = () => openNeeded(false);
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && close();
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, []);
  const needs = r?.needs ?? [];
  // (the band chosen stays there to be let go of, though nobody's on it any more)
  const has = N.bandsOf(needs, BANDS);
  const bands = BANDS.filter((b) => b === band || has.includes(b));
  const { rows, hold } = useSteady(useMemo(() => N.narrow(needs, cfg.what, band, words), [needs, cfg.what, band, words]), cfg);
  const toggle = (k: string) =>
    setOpen((was) => {
      const o = new Set(was);
      if (!o.delete(k)) o.add(k);
      return o;
    });
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && close()}>
      <section className="picker need-all" role="dialog" aria-label="Needed: on the air now">
        <header>
          <h2>Needed</h2>
          <span className="dim">{r ? `${rows.length < needs.length ? `${rows.length} of ` : ''}${needs.length} on the air now` : ''}</span>
          <button className="btn" aria-label="Close" onClick={close}>
            ✕
          </button>
        </header>
        <div className="need-set">
          <What cfg={cfg} />
          <select aria-label="Not yet" value={cfg.until} onChange={(e) => setCfg({ until: e.target.value as N.Until })}>
            <option value="worked">not worked</option>
            <option value="confirmed">not confirmed</option>
          </select>
          <select aria-label="Where" value={cfg.per} onChange={(e) => setCfg({ per: e.target.value as N.Per })}>
            <option value="any">at all</option>
            <option value="band">on the band</option>
            <option value="mode">in the mode</option>
            <option value="slot">on the band in the mode</option>
          </select>
          <span className="need-btns" role="group" aria-label="Modes">
            {(['CW', 'PHONE', 'DATA'] as ModeGroup[]).map((m) => {
              const on = cfg.modes.includes(m);
              return (
                <button key={m} type="button" className={`btn ${on ? 'on' : ''}`} aria-pressed={on} disabled={on && cfg.modes.length === 1} onClick={() => setCfg({ modes: on ? cfg.modes.filter((x) => x !== m) : [...cfg.modes, m] })}>
                  {N.GROUP_NAME[m]}
                </button>
              );
            })}
          </span>
        </div>
        {(needs.length > 0 || band || words) && (
          <div className="need-set need-find">
            <input type="search" aria-label="Find" placeholder="Call or country" value={words} onChange={(e) => (setWords(e.target.value), setShown(PAGE))} />
            <span className="need-btns" role="group" aria-label="Band">
              {['', ...bands].map((b) => (
                <button key={b} type="button" className={`btn ${band === b ? 'on' : ''}`} aria-pressed={band === b} onClick={() => (setBand(b), setShown(PAGE))}>
                  {b || 'All bands'}
                </button>
              ))}
            </span>
          </div>
        )}
        <div className="need-body">
          <Notes cfg={cfg} r={r} account={account} listed={needs.length} />
          {needs.length > 0 && !rows.length && <p className="dim need-note">None of the {needs.length} is that.</p>}
          <div className="need-list" {...hold}>
            {rows.slice(0, shown).map((n) => (
              <div key={n.key} className="need-item">
                <Row n={n} s={n.stations[0]!} cfg={cfg} now={now} menu={menu} done={close} />
                {n.stations.length > 1 && (
                  <button type="button" className="need-more" aria-expanded={open.has(n.key)} onClick={() => toggle(n.key)}>
                    {open.has(n.key) ? 'Fewer' : `${n.stations.length - 1} more on the air`}
                  </button>
                )}
                {open.has(n.key) && n.stations.slice(1).map((s) => <Row key={s.call + s.hz} n={n} s={s} cfg={cfg} now={now} more menu={menu} done={close} />)}
              </div>
            ))}
          </div>
          {rows.length > shown && (
            <button className="btn" onClick={() => setShown(shown + PAGE)}>
              Show more ({rows.length - shown})
            </button>
          )}
        </div>
        {menu.menu}
      </section>
    </div>
  );
}
