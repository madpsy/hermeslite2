// RADE in the page: the receiver strip's readout for a receiver in RADE (sync, SNR, the offset with "zero it"), and
// the RADE panel (opened when a receiver is switched into RADE; a float that pops out into a window like the others):
// every receiver in RADE, FreeDV Reporter's list of stations on air (a click tunes to one; this station on it or
// not, with its message), the callsigns heard (with a click to log them), the speech's options.

import { notify, useStore } from '../store';
import * as V from '../engine/vfos';
import * as LB from '../engine/logbook';
import * as R from '../engine/rade/runs';
import { usePanel } from './Dock';
import * as tune from './tunectl';
import * as xvtrctl from './xvtrctl';
import * as X from '../engine/xvtr';
import { dialsFor } from '../engine/rade/dials';
import { Mode } from '../wire/gen/control_pb';
import { modeParams } from './Receiver';
import * as P from '../engine/prefs';
import { useState } from 'react';
import * as MH from '../engine/maidenhead';
import { useStation } from '../engine/station';
import * as F from './fdvctl';
import { CallFlag } from './CallFlag';
import { openLookup } from './Qrz';
import * as Q from '../engine/qrz';
import { PlaceFilters, useCtyIn } from './PlaceFilters';
import { MultiPick } from './MultiPick';
import { bandsIn } from './BandPick';
import * as LF from '../engine/logfields';
import * as cty from '../engine/cty';
import { placePasses } from '../engine/ftfilter';
import * as reporting from '../engine/reporting';
import { modeItems, modePasses } from '../engine/rade/modes';
import type { FreedvStation } from '../wire/gen/control_pb';

const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16);
const db = (x: number) => (Number.isFinite(x) ? `${x.toFixed(0)} dB` : '–');
const hz = (x: number) => (Number.isFinite(x) ? `${x > 0 ? '+' : ''}${x.toFixed(0)} Hz` : '–');

/** The receiver's dial moved by the offset RADE measures (the signal centred again): the offset is in the audio, so
 *  on the lower sideband the dial goes the other way. */
function zero(rx: number, offset: number): void {
  if (!Number.isFinite(offset) || Math.abs(offset) < 1 || !tune.free(rx)) return;
  const lsb = (useStore.getState().receivers[rx]?.params?.highHz ?? 1) <= 0;
  tune.tuneTo(rx, Math.round(tune.dialOf(rx) + (lsb ? -offset : offset)));
}

/** A receiver's squelch on or off, as its SQL button sets it (in RADE: silence until the decoder finds a signal). */
function squelch(rx: number, on: boolean): void {
  const st = useStore.getState();
  const sq = st.receivers[rx]?.params?.squelch;
  st.send({ case: 'receiverUpdate', value: { receiverId: rx, params: { squelch: { on, snrDb: sq?.snrDb ?? 10, hangMs: sq?.hangMs ?? 500 } } } } as never);
}

function syncTitle(s: R.RadeStatus | undefined, pool: R.RadeStore['pool']): string {
  if (pool.state === 'error') return `RADE’s receiver didn’t start: ${pool.error ?? 'unknown error'}`;
  if (pool.state !== 'ready') return 'RADE’s receiver is loading';
  if (!s?.sync) return 'Looking for a RADE signal (it finds one within ±100 Hz of the dial)';
  return `Locked to a RADE signal: ${db(s.snr)} SNR in 3 kHz, ${hz(s.offset)} off`;
}

/** A calling frequency: the selected receiver there, in RADE. */
function goTo(rfHz: number): void {
  const st = useStore.getState();
  const rx = st.selectedRx;
  if (rx === null || !st.receivers[rx]) return notify('No receiver to tune: add one first');
  if (!tune.free(rx)) return;
  const hz = xvtrctl.toIf(rfHz);
  const p = st.receivers[rx]!.params;
  const extra = p?.mode === Mode.RADE ? {} : { ...modeParams(Mode.RADE, 0) };
  tune.tuneTo(rx, hz, extra);
}

/** The calling frequencies the radio reaches, each a button. */
function Dials() {
  useStore((x) => x.xvtr);
  useStore((x) => x.radios);
  const xs = xvtrctl.list();
  const dials = dialsFor((hz) => X.toIf(xs, '', hz).xvtr !== '');
  return (
    <div className="rade-dials" role="group" aria-label="RADE calling frequencies">
      {dials.map((hz) => (
        <button key={hz} className="btn" title={`Tune the selected receiver to ${(hz / 1e3).toFixed(1)} kHz in RADE (FreeDV’s calling frequency)`} onClick={() => goTo(hz)}>
          {hz >= 1e9 ? (hz / 1e6).toFixed(3) : (hz / 1e3).toFixed(1)}
        </button>
      ))}
    </div>
  );
}

/** The strip's readout, in the mode's own controls. */
export function RadeReadout({ rx }: { rx: number }) {
  const s = R.useRade((x) => x.status[rx]);
  const pool = R.useRade((x) => x.pool);
  const [open, setOpen] = usePanel('rade');
  const sync = !!s?.sync;
  return (
    <span className={`rade-x mode-x ${sync ? 'sync' : ''}`}>
      <span className={`rade-led ${pool.state === 'error' ? 'bad' : ''}`} title={syncTitle(s, pool)} aria-label={sync ? 'In sync' : 'Not in sync'} role="img" />
      {/* (every part keeps its place in and out of sync, so the strip never changes width or wraps) */}
      <span className="st-l rade-st" title={syncTitle(s, pool)}>
        {pool.state === 'error' ? 'failed' : pool.state !== 'ready' ? 'loading' : sync ? db(s!.snr) : 'no sync'}
      </span>
      <button
        className={`btn rade-zero ${sync ? '' : 'rade-hide'}`}
        aria-hidden={!sync}
        tabIndex={sync ? 0 : -1}
        title={sync ? `${hz(s!.offset)} off: move the dial by that, centring the signal` : undefined}
        onClick={() => sync && zero(rx, s!.offset)}
        disabled={!sync || Math.abs(s!.offset) < 1}
      >
        {sync ? hz(s!.offset) : '+0 Hz'}
      </button>
      <span className="rade-call rade-lastcall" title={s?.call ? `The last callsign read from an end of over, at ${hhmm(s.callAt)} UTC` : undefined}>
        {s?.call && <Call call={s.call} />}
      </span>
      <button className={`btn ${open ? 'on' : ''}`} aria-pressed={open} title="The RADE panel: the receivers in RADE, the callsigns heard, the speech’s options" onClick={() => setOpen(!open)}>
        RADE…
      </button>
    </span>
  );
}

/** The panel's contents. */
/** When the service last saw it transmit ("" never), as hh:mm UTC. */
function lastTx(s: FreedvStation): string {
  const t = Date.parse(s.lastTx);
  return Number.isFinite(t) ? hhmm(t) : '';
}

/** A callsign with its flag: a click looks it up when lookups are set up (a QRZ.com account), plain text otherwise. */
function Call({ call }: { call: string }) {
  const ok = Q.ready(Q.useQrz((s) => s.account));
  const c = call.toUpperCase();
  return (
    <>
      <CallFlag call={c} />
      {ok ? (
        <button className="rade-lookup" title={`Look ${c} up on QRZ.com`} onClick={() => openLookup(c)}>
          {c}
        </button>
      ) : (
        c
      )}
    </>
  );
}

/** Whether a station has the search (upper case) in any of what the list shows of it. */
export function matches(s: FreedvStation, q: string): boolean {
  const hz = Number(s.freqHz);
  const khz = hz > 0 ? (hz / 1e3).toFixed(1) : '';
  return [s.callsign, s.grid, khz, s.mode, s.message, s.version, s.rxCallsign].some((x) => x.toUpperCase().includes(q));
}

/** The bands to choose among: those the stations are on, and those chosen (they stay to be unchosen). */
function bandItems(all: FreedvStation[], chosen: string[]) {
  const on = bandsIn(all.filter((s) => s.freqHz > 0n).map((s) => ({ dialHz: Number(s.freqHz) })));
  const extra = chosen.filter((b) => !on.includes(b));
  return [...on, ...extra].map((b) => ({ key: b, label: b }));
}

/** The stations on air, as FreeDV Reporter lists them: a click on one tunes the selected receiver there in RADE. */
function OnAir() {
  const list = F.useFdv((x) => x.list);
  const showUs = F.useFdv((x) => x.showUs);
  const message = F.useFdv((x) => x.message);
  const rep = reporting.useSettings();
  const me = useStation();
  useStore((x) => x.xvtr);
  const [radeOnly, setRadeOnly] = useState(P.get('radeOnly'));
  const [reach, setReach] = useState(P.get('radeReach'));
  const [place, setPlace] = useState(P.get('radePlace'));
  const [bands, setBands] = useState(P.get('radeBands'));
  const [modes, setModes] = useState(P.get('radeModes'));
  const [search, setSearch] = useState('');
  const q = search.trim().toUpperCase();
  const ctyIn = useCtyIn();
  const xs = xvtrctl.list();
  const covered = (hz: number) => hz > 0 && (hz <= 38.4e6 || X.toIf(xs, '', hz).xvtr !== '');
  const all = list?.stations ?? [];
  const rows = all
    .filter((s) => !radeOnly || s.mode === '' || s.mode.startsWith('RADE'))
    .filter((s) => !reach || covered(Number(s.freqHz)))
    .filter((s) => placePasses(place, ctyIn ? cty.lookup(s.callsign) : null))
    .filter((s) => bands.length === 0 || bands.includes(LF.bandOf(Number(s.freqHz))))
    .filter((s) => modePasses(modes, s.mode))
    .filter((s) => !q || matches(s, q))
    .sort((a, b) => Number(b.transmitting) - Number(a.transmitting) || Number(a.freqHz) - Number(b.freqHz) || a.callsign.localeCompare(b.callsign));
  const state = !list
    ? 'connecting…'
    : list.error
      ? list.error
      : !list.connected
        ? 'connecting…'
        : list.reporting
          ? `${all.length} stations; this station reports as ${me.call}`
          : `${all.length} stations; only looking (${!rep.freedv ? 'reporting to FreeDV Reporter is off in Station' : !me.call || !me.locator ? 'the station needs a callsign and a locator' : 'a signed-in page reports'})`;
  return (
    <>
      <div className="rade-head">
        <h3>On air</h3>
        <span className="grow" />
        <label title="Only the stations whose last transmission was RADE (or that haven’t transmitted yet)">
          <input type="checkbox" checked={radeOnly} onChange={(e) => (setRadeOnly(e.target.checked), P.put('radeOnly', e.target.checked))} /> RADE only
        </label>
        <label title="Only the stations on frequencies the radio reaches (its own range, and its transverters’)">
          <input type="checkbox" checked={reach} onChange={(e) => (setReach(e.target.checked), P.put('radeReach', e.target.checked))} /> Reachable
        </label>
        <MultiPick
          label="Band"
          title="Only the stations on these bands"
          items={bandItems(all, bands)}
          chosen={bands}
          onChange={(b) => {
            setBands(b);
            P.put('radeBands', b);
          }}
          empty="No station has a frequency yet"
        />
        <MultiPick
          label="Mode"
          title="Only the stations whose last transmission was in these modes (RADEV1, RADEV2), as their program reports them to FreeDV Reporter; none chosen: any (a station that hasn’t transmitted yet has no mode, so choosing one leaves it out)"
          items={modeItems(
            all.map((s) => s.mode),
            modes,
          )}
          chosen={modes}
          onChange={(m) => {
            setModes(m);
            P.put('radeModes', m);
          }}
        />
        <PlaceFilters
          f={place}
          what="stations"
          onChange={(f) => {
            const v = { countries: f.countries, continents: f.continents };
            setPlace(v);
            P.put('radePlace', v);
          }}
        />
      </div>
      <div className={`rade-fdv ${list?.error ? 'bad' : ''}`} title="FreeDV Reporter (qso.freedv.org): the stations running FreeDV’s modes now, as FreeDV’s own program shows them">
        FreeDV Reporter: {state}
      </div>
      <div className="rade-us">
        <div className="rade-half">
          <label
            title={
              rep.freedv
                ? 'This station on FreeDV Reporter’s list as on air while a receiver is in RADE: its frequency, and the stations it hears (FreeDV’s “hide” unticked)'
                : 'Reporting to FreeDV Reporter is off for this session (Station): this station isn’t on the list whatever this says'
            }
          >
            <input type="checkbox" checked={showUs} disabled={!rep.freedv} onChange={(e) => F.setShowUs(e.target.checked)} /> Show us as on air
          </label>
          <input
            className="rade-msg"
            aria-label="Message"
            placeholder="Message beside this station"
            maxLength={100}
            disabled={!rep.freedv}
            value={message}
            onChange={(e) => F.setMessage(e.target.value)}
            title="What FreeDV Reporter shows beside this station (FreeDV’s message)"
          />
        </div>
        <input
          className="rade-half rade-search"
          type="search"
          aria-label="Search the stations"
          placeholder="Search: call, locator, frequency, message, software…"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          title="Only the stations with this in their callsign, locator, frequency (kHz), mode, message, software or the station they last heard"
        />
      </div>
      {rows.length === 0 ? (
        <p className="rade-none">{list?.connected ? (all.length ? 'No station matches the filters.' : 'Nobody is on the list.') : ''}</p>
      ) : (
        <div className="rade-onair-wrap">
          <table className="rade-heard rade-onair">
            <thead>
              <tr>
                <th>Call</th>
                <th>Locator</th>
                <th title="Distance from this station">km</th>
                <th title="Its dial (USB); click to tune there in RADE">Frequency</th>
                <th title="Its last transmit mode">Mode</th>
                <th title="When it last transmitted (UTC)">Last TX</th>
                <th title="The last station it heard, and that station’s SNR">Heard</th>
                <th>Message</th>
                <th>Software</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((s) => {
                const hz = Number(s.freqHz);
                const p = me.locator && MH.isLocator(s.grid) ? MH.path(me.locator, s.grid) : null;
                const mine = me.call !== '' && s.callsign.toUpperCase() === me.call.toUpperCase();
                return (
                  <tr key={s.sid} className={`${s.transmitting ? 'tx' : ''} ${mine ? 'mine' : ''}`} title={mine ? 'This station, as FreeDV Reporter shows it' : undefined}>
                    <td className="rade-call">
                      {s.transmitting && <span className="rade-led bad" role="img" aria-label="Transmitting" title="Transmitting now" />} <Call call={s.callsign} />
                    </td>
                    <td>{s.grid}</td>
                    <td>{p ? Math.round(p.km).toLocaleString() : ''}</td>
                    <td>
                      {hz > 0 && (
                        <button
                          className="btn"
                          disabled={!covered(hz)}
                          title={covered(hz) ? `Tune the selected receiver to ${(hz / 1e3).toFixed(1)} kHz in RADE` : 'Outside what the radio reaches'}
                          onClick={() => goTo(hz)}
                        >
                          {hz >= 1e9 ? (hz / 1e6).toFixed(3) : (hz / 1e3).toFixed(1)}
                        </button>
                      )}
                    </td>
                    <td>{s.mode}</td>
                    <td>{lastTx(s)}</td>
                    <td>
                      {s.rxCallsign && (
                        <>
                          <Call call={s.rxCallsign} />
                          {Number.isFinite(s.rxSnr) ? ` ${s.rxSnr.toFixed(0)} dB` : ''}
                        </>
                      )}
                    </td>
                    <td className="rade-msgcell" title={s.message}>
                      {s.message}
                    </td>
                    <td title={`${s.rxOnly ? 'Receive only' : 'Transmits'}`}>{s.version}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}

export function RadePanel() {
  const status = R.useRade((x) => x.status);
  const heard = R.useRade((x) => x.heard);
  const pool = R.useRade((x) => x.pool);
  const bwe = R.useRade((x) => x.bwe);
  const receivers = useStore((x) => x.receivers);
  const ids = Object.keys(receivers).map(Number);
  const rade = Object.keys(status)
    .map(Number)
    .sort((a, b) => a - b);
  const log = (call: string) => {
    LB.openHook?.();
    setTimeout(() => LB.clicked(call), 60);
  };
  return (
    <section className="rade-panel" aria-label="RADE">
      {pool.state === 'error' && <p className="rade-err">RADE’s receiver didn’t start: {pool.error ?? 'unknown error'}</p>}
      {rade.length === 0 ? (
        <p className="rade-none">No receiver is in RADE: choose RADE among a receiver’s modes (FreeDV’s RADE V1 digital voice, on USB).</p>
      ) : (
        <table className="rade-rx">
          <tbody>
            {rade.map((rx) => {
              const s = status[rx]!;
              const p = receivers[rx]?.params;
              return (
                <tr key={rx} className={s.sync ? 'sync' : ''}>
                  <th scope="row">{V.letter(ids, rx)}</th>
                  <td>{(tune.dialOf(rx) / 1e3).toFixed(1)} kHz</td>
                  <td>
                    <span className="rade-led" title={syncTitle(s, pool)} role="img" aria-label={s.sync ? 'In sync' : 'Not in sync'} /> {s.sync ? 'in sync' : 'no sync'}
                  </td>
                  <td title="SNR in 3 kHz">{s.sync ? db(s.snr) : ''}</td>
                  <td>
                    {/* (there out of sync too, hidden: the row keeps its height) */}
                    <button
                      className={`btn rade-zero ${s.sync ? '' : 'rade-hide'}`}
                      aria-hidden={!s.sync}
                      tabIndex={s.sync ? 0 : -1}
                      title={s.sync ? 'Move the dial by the offset, centring the signal' : undefined}
                      onClick={() => s.sync && zero(rx, s.offset)}
                      disabled={!s.sync || Math.abs(s.offset) < 1}
                    >
                      {s.sync ? hz(s.offset) : '+0 Hz'}
                    </button>
                  </td>
                  <td>
                    <label title="The receiver’s squelch (its SQL): on, silence until the decoder finds a signal; off, the band is heard while it looks">
                      <input type="checkbox" checked={!!p?.squelch?.on} onChange={(e) => squelch(rx, e.target.checked)} /> SQL
                    </label>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
      <div className="rade-head">
        <h3>Calling frequencies</h3>
      </div>
      <Dials />
      <OnAir />
      <div className="rade-head">
        <h3>Heard</h3>
        <span className="grow" />
        <label title="FreeDV’s bandwidth extension: the speech at 48 kHz, its top octave made by Opus’s network (as FreeDV plays it). Off: the decoder’s own 16 kHz, less work for a slow device.">
          <input type="checkbox" checked={bwe} onChange={(e) => R.setBwe(e.target.checked)} /> Wideband speech
        </label>
        <button className="btn" disabled={!heard.length} onClick={R.clearHeard} title="Forget the callsigns heard">
          Clear
        </button>
      </div>
      {heard.length === 0 ? (
        <p className="rade-none">Callsigns are read from the end of each over (FreeDV sends the operator’s call there).</p>
      ) : (
        <table className="rade-heard">
          <thead>
            <tr>
              <th>Call</th>
              <th>UTC</th>
              <th>Frequency</th>
              <th title="SNR in 3 kHz, at the end of the over">SNR</th>
              <th title="Overs heard">Overs</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {heard.map((h) => (
              <tr key={h.call}>
                <td className="rade-call">
                  <Call call={h.call} />
                </td>
                <td>{hhmm(h.at)}</td>
                <td>{h.hz ? `${(h.hz / 1e3).toFixed(1)} kHz` : ''}</td>
                <td>{db(h.snr)}</td>
                <td>{h.overs}</td>
                <td>
                  <button className="btn" title={`Log ${h.call}: into the logbook’s entry (the frequency and mode the receiver’s)`} onClick={() => log(h.call)}>
                    Log
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
