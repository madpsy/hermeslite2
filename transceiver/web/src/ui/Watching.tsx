// The Notifications window's Watching tab: the wanted list (entities by band and mode, calling CQ or heard at all,
// while needed, heard me), whether spots count, the watchlist (calls, prefixes, grid squares), and what else is watched
// for without being set (called me, DXpeditions, band openings, the station's health, new confirmations).

import { useEffect, useMemo, useState, useSyncExternalStore } from 'react';
import * as cty from '../engine/cty';
import * as host from '../engine/decoders/host';
import { MODE_NAME } from '../engine/decoders/spec';
import { STRIP } from '../engine/logfields';
import { skimmer } from '../engine/skim/skimmer';
import { MODES as SKIM_MODES } from '../engine/skim/modes';
import * as Wt from '../engine/watch';
import { useStore } from '../store';
import * as spotsctl from './spotsctl';
import * as wc from './watchctl';

const BANDS = [...STRIP, '2m'];

const useCfg = () => useSyncExternalStore(wc.onCfg, wc.cfg);

/** What hears now: the modes decoded in this page, a spot source on. */
function useRunning(): Wt.Running {
  const [tick, setTick] = useState(0);
  useEffect(() => {
    const offs = [host.onChange(() => setTick((t) => t + 1)), skimmer().subscribe(() => setTick((t) => t + 1))];
    return () => offs.forEach((f) => f());
  }, []);
  const spotCfg = useStore((s) => s.spotCfg);
  return useMemo(() => {
    const modes = new Set<string>();
    const sk = skimmer().get();
    if (sk.state === 'running') for (const b of sk.settings.bands) for (const m of b.modes) modes.add(SKIM_MODES.find((x) => x.id === m)?.name ?? '');
    for (const [, i] of host.ftInstances()) modes.add(MODE_NAME[i.mode]);
    if (host.wsprInstances().length) modes.add('WSPR');
    if (host.fst4wInstances().length) modes.add('FST4W');
    for (const [rx, i] of host.textInstances()) modes.add(host.cwInstance(rx) === i ? 'CW' : 'RTTY');
    if (host.pskInstances().length) modes.add('PSK');
    if (host.js8Instances().length) modes.add('JS8');
    return { modes, spots: !!(spotCfg.cluster || spotCfg.rbn || spotCfg.pota || spotsctl.sourceOn(spotCfg, 'sota') || spotCfg.wwff) };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tick, spotCfg]);
}

export function Watching() {
  const c = useCfg();
  const run = useRunning();
  const put = (p: Partial<Wt.WatchCfg>) => wc.setCfg({ ...c, ...p });
  const putEntry = (id: string, p: Partial<Wt.Wanted>) => put({ wanted: c.wanted.map((w) => (w.id === id ? { ...w, ...p } : w)) });
  const add = (any: boolean) => put({ wanted: [...c.wanted, { ...Wt.newWanted(`w${Date.now().toString(36)}`), any }] });
  const [words, setWords] = useState(() => c.words.join(' '));
  useEffect(() => setWords(c.words.join(' ')), [c.words]);
  const heardNow = [...run.modes].filter(Boolean).sort();
  return (
    <div className="watch">
      <section>
        <div className="notif-row">
          <h3>Wanted</h3>
          <span className="notif-grow" />
          <button className="btn" onClick={() => add(false)}>
            Add entities…
          </button>
          <button className="btn" disabled={c.wanted.some((w) => w.any)} title="Every entity the logbook in use still needs (on the band, in the mode)" onClick={() => add(true)}>
            Add: any I still need
          </button>
        </div>
        <p className="dim notif-note">
          Told when a station from an entity you want is decoded here (the skimmer, an FT8, FT4, FT2, FST4, WSPR, FST4W, CW, RTTY, PSK or JS8 decoder) calling CQ. Hearing now: {heardNow.length ? `${heardNow.join(', ')}${run.spots ? ', and spots' : ''}` : run.spots ? 'spots only' : 'nothing'}. Nothing is sent: the notification tunes, or opens the decoder.
        </p>
        {c.wanted.length === 0 && <p className="picker-empty">Nothing wanted yet: add entities, or “any I still need”; or ★ a spot or a DXpedition.</p>}
        {c.wanted.map((w) => (
          <Entry key={w.id} w={w} why={Wt.coverage(w, run, c.wantedSpots)} put={(p) => putEntry(w.id, p)} drop={() => put({ wanted: c.wanted.filter((x) => x.id !== w.id) })} />
        ))}
        <label className="notif-row">
          <input type="checkbox" checked={c.wantedSpots} onChange={(e) => put({ wantedSpots: e.target.checked })} />
          Spots count too (cluster, RBN, POTA, WWFF: someone else heard it, so it may not be heard here)
        </label>
      </section>
      <section>
        <h3>Watchlist</h3>
        <p className="dim notif-note">Calls (G4ABC), prefixes (VK9*) and grid squares (JO01, IO91wm): told when one is decoded here or spotted, once in 30 minutes each.</p>
        <textarea
          className="watch-words"
          rows={2}
          aria-label="Watchlist"
          placeholder="G4ABC VK9* JO01"
          value={words}
          onChange={(e) => setWords(e.target.value)}
          onBlur={() => {
            const w = Wt.cleanWatch(words);
            setWords(w.join(' '));
            if (w.join(' ') !== c.words.join(' ')) put({ words: w });
          }}
        />
        {words.trim() && Wt.cleanWatch(words).length < words.trim().split(/[\s,;]+/).length && <p className="dim notif-note">Some words aren't a call, a prefix ending in * or a grid square: they're dropped.</p>}
        <label className="notif-row">
          <input type="checkbox" checked={c.wordSpots} onChange={(e) => put({ wordSpots: e.target.checked })} />
          Spots count too
        </label>
      </section>
      <section>
        <h3>Also watched for</h3>
        <ul className="dim notif-note watch-also">
          <li>Called me: a station sending your call (an FT message to you, “YOURCALL DE …” in CW or RTTY, your call said in a transcript); not while an FT sequencer is answering, nor within 3 minutes of your transmitting in CW and voice.</li>
          <li>DXpeditions: an announced one heard or spotted (each band and mode once a day), QRT spotted, and its last day if you need the entity.</li>
          <li>Band openings: a band filling with stations from a continent (6 or more in 10 minutes, 4 times the hour before), on a band decoded here for that hour.</li>
          <li>Station health: TX stopped by a trip, a fault or the time-out; SWR rising at a frequency over the session; an amplifier fault; PA temperature; the ATU finding no match; the reference clock lost.</li>
          <li>New confirmations: a QSL or LoTW confirmation of an entity, band or mode you hadn't confirmed.</li>
        </ul>
        <p className="dim notif-note">Each has its delivery and sound under Categories. While you transmit they wait (health excepted), and come once you stop.</p>
      </section>
    </div>
  );
}

function Entry({ w, why, put, drop }: { w: Wt.Wanted; why: string | null; put: (p: Partial<Wt.Wanted>) => void; drop: () => void }) {
  const [text, setText] = useState('');
  const names = useMemo(() => cty.entities().map((e) => e.name), []);
  const addEntity = (v: string) => {
    const t = v.trim();
    if (!t) return false;
    const name = names.find((n) => n.toLowerCase() === t.toLowerCase()) ?? cty.lookup(t.toUpperCase())?.name;
    if (!name) return false;
    if (!w.entities.includes(name)) put({ entities: [...w.entities, name] });
    setText('');
    return true;
  };
  const toggle = <T extends string>(list: T[], v: T) => (list.includes(v) ? list.filter((x) => x !== v) : [...list, v]);
  return (
    <div className={`watch-entry ${w.on ? '' : 'off'}`}>
      <div className="notif-row">
        <label title="Watched for, or not">
          <input type="checkbox" checked={w.on} onChange={(e) => put({ on: e.target.checked })} /> On
        </label>
        {w.any ? (
          <span className="watch-any">Any entity I still need</span>
        ) : (
          <>
            {w.entities.map((e) => {
              const ent = cty.entities().find((x) => x.name === e);
              return (
                <span key={e} className="watch-chip">
                  {ent?.iso2 ? `${cty.flag(ent.iso2)} ` : ''}
                  {e}
                  <button className="watch-x" aria-label={`Remove ${e}`} onClick={() => put({ entities: w.entities.filter((x) => x !== e) })}>
                    ×
                  </button>
                </span>
              );
            })}
            <input
              className="watch-pick"
              list="watch-entities"
              aria-label="Add an entity (its name, a prefix or a call)"
              placeholder="Entity, prefix or call…"
              value={text}
              onChange={(e) => {
                setText(e.target.value);
                // (a name picked from the list: in at once)
                if (names.includes(e.target.value)) addEntity(e.target.value);
              }}
              onKeyDown={(e) => e.key === 'Enter' && addEntity(text)}
            />
            <datalist id="watch-entities">
              {names.map((n) => (
                <option key={n} value={n} />
              ))}
            </datalist>
          </>
        )}
        <span className="notif-grow" />
        <button className="btn" aria-label="Remove this entry" onClick={drop}>
          Remove
        </button>
      </div>
      <div className="notif-row watch-chips" role="group" aria-label="Bands">
        <span className="notif-label dim">Bands {w.bands.length ? '' : '(any)'}</span>
        {BANDS.map((b) => (
          <button key={b} className={`btn small ${w.bands.includes(b) ? 'on' : ''}`} aria-pressed={w.bands.includes(b)} onClick={() => put({ bands: toggle(w.bands, b) })}>
            {b}
          </button>
        ))}
      </div>
      <div className="notif-row watch-chips" role="group" aria-label="Modes">
        <span className="notif-label dim">Modes {w.modes.length ? '' : '(any)'}</span>
        {Wt.MODE_CHOICES.map((m) => (
          <button key={m} className={`btn small ${w.modes.includes(m) ? 'on' : ''}`} aria-pressed={w.modes.includes(m)} onClick={() => put({ modes: toggle(w.modes, m) })}>
            {m}
          </button>
        ))}
      </div>
      <div className="notif-row">
        <select aria-label="When" value={w.trigger} onChange={(e) => put({ trigger: e.target.value as Wt.Trigger })}>
          <option value="cq">Calling CQ</option>
          <option value="heard">Heard at all</option>
        </select>
        <select aria-label="Heard me" value={w.heardMe} onChange={(e) => put({ heardMe: e.target.value as Wt.HeardMe })} title="Must have heard me: it sent your call in the last hour, or reported your signal at PSK Reporter in the last 20 minutes (nearby: or a reporter in its entity did)">
          <option value="off">Whether it hears me or not</option>
          <option value="strict">Only if it has heard me</option>
          <option value="nearby">If it, or a station near it, has heard me</option>
        </select>
        <select aria-label="While needed" value={w.any && w.need === 'always' ? 'worked' : w.need} onChange={(e) => put({ need: e.target.value as Wt.WhileNeeded })}>
          {!w.any && <option value="always">Always</option>}
          <option value="worked">Until worked (on the band, in the mode)</option>
          <option value="confirmed">Until confirmed (on the band, in the mode)</option>
        </select>
        <label title="Weaker than this isn't told (blank: any)">
          SNR ≥{' '}
          <input
            type="number"
            className="watch-snr"
            min={-40}
            max={40}
            value={w.minSnr ?? ''}
            placeholder="any"
            aria-label="Minimum SNR, dB"
            onChange={(e) => put({ minSnr: e.target.value === '' ? null : Math.max(-40, Math.min(40, Math.round(Number(e.target.value)))) })}
          />{' '}
          dB
        </label>
        <label title="A CQ directed to another continent (“CQ NA” heard in Europe), or “CQ DX” from your own continent: told too">
          <input type="checkbox" checked={w.directed} onChange={(e) => put({ directed: e.target.checked })} /> Directed CQs that leave me out
        </label>
      </div>
      <div className="notif-row">
        <input className="watch-note" aria-label="A note, shown with the notification" placeholder="A note, shown with it (“need 30 m CW”)" value={w.note} maxLength={200} onChange={(e) => put({ note: e.target.value })} />
      </div>
      {why && <p className="watch-why">⚠ {why}</p>}
      {!w.any && w.entities.length === 0 && <p className="watch-why">Add an entity: until then this entry matches nothing.</p>}
    </div>
  );
}

/** "Want this": a star by a call (its entity) or an entity, on the wanted list or off it. */
export function WantStar({ call, entity }: { call?: string; entity?: string }) {
  const c = useCfg();
  const name = entity ?? (call ? (cty.lookup(call)?.name ?? '') : '');
  if (!name) return null;
  const on = wc.isWanted(name, c);
  return (
    <button className={`want-star ${on ? 'on' : ''}`} aria-pressed={on} title={on ? `${name} is on your wanted list: click to take it off` : `Want ${name}: told when it calls CQ (Notifications → Watching)`} onClick={(e) => (e.stopPropagation(), wc.toggleWanted(name))}>
      {on ? '★' : '☆'}
    </button>
  );
}
