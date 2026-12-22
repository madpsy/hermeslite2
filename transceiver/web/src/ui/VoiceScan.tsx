// The Voice scan panel: the voice the radio's signal scan hears in what its DDCs cover (single sideband and AM), by
// band (low to high), by frequency within each, a click tuning the selected receiver to one; Scan, stepping the
// selected receiver through them in turn; what it shows (the least SNR, the phone segments only), whether Voice spots
// mark them in the panes, and which bands it can't hear now (no DDC on them).

import { useEffect, useMemo, useRef, useState } from 'react';
import { useStore } from '../store';
import * as SG from '../engine/sigscan';
import * as P from '../engine/prefs';
import * as VS from '../engine/voicescanstep';
import { at } from '../engine/bandplan';
import { Toggle } from './controls';
import * as spotsctl from './spotsctl';
import * as tune from './tunectl';
import type { ScanSignal } from '../wire/gen/control_pb';

/** A band's name to read: 40 m (a plan's own names as they are). */
const bandName = (n: string) => (/^\d+$/.test(n) ? `${n} m` : n);

/** How long ago, to read: 4 s, 2 min. */
function ago(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} s` : `${Math.round(s / 60)} min`;
}

/** The kHz to read: 7 103, 3 708.5 (the Hz kept when not on 100 Hz). */
export function khz(hz: number): string {
  const k = hz / 1000;
  return Number.isInteger(Math.round(hz) / 100) ? k.toFixed(1).replace(/\.0$/, '') : k.toFixed(2);
}

/** The stations listed now, in the order Scan takes them (the panel's). */
function listed(): ScanSignal[] {
  const st = useStore.getState();
  return st.scan ? VS.scanOrder(SG.voiceShown(st.scan, st.spotCfg.sig, st.bandPlan)) : [];
}

/** A scan going on: the receiver it tunes, the station it is on, where it set the dial and when. */
interface Run {
  rx: number;
  cur: VS.Station | null;
  setHz: number;
  setAt: number;
}

/** How long a scan's reason for stopping stays shown (ms). */
const STOPPED_SHOWN_MS = 15_000;

export function VoiceScanPanel() {
  const scan = useStore((s) => s.scan);
  const plan = useStore((s) => s.bandPlan);
  const c = useStore((s) => s.spotCfg.sig);
  const voiceOn = useStore((s) => s.spotCfg.voice);
  const bound = useStore((s) => s.bound);
  const selected = useStore((s) => s.selectedRx);
  const keyed = useStore((s) => !!s.tx?.keyed);
  const put = (p: Partial<SG.SigCfg>) => spotsctl.setCfg({ sig: { ...c, ...p } });
  // (the ages move on between reports)
  const [, tick] = useState(0);
  useEffect(() => {
    const t = setInterval(() => tick((n) => n + 1), 5000);
    return () => clearInterval(t);
  }, []);
  const groups = useMemo(() => {
    if (!scan) return [];
    const by = new Map<string, ScanSignal[]>();
    for (const s of SG.voiceShown(scan, c, plan)) {
      const b = at(plan, s.hz).band?.name ?? '';
      by.set(b, [...(by.get(b) ?? []), s]);
    }
    return [...by.entries()].map(([band, list]) => ({ band, list: list.sort((a, b) => a.hz - b.hz) })).sort((a, b) => (a.list[0]?.hz ?? 0) - (b.list[0]?.hz ?? 0));
  }, [scan, c, plan]);
  const missing = useMemo(() => SG.uncovered(scan, plan), [scan, plan]);
  const n = groups.reduce((a, g) => a + g.list.length, 0);
  const age = (s: ScanSignal) => (scan ? Number(scan.nowMs) - Number(s.lastMs) : 0);

  // Scan: each step reads the list again, and first sees whether to stop (twice a second, so a key or a tune by hand
  // is seen at once and nothing is retuned while transmitting).
  const [dwell, setDwell] = useState(() => P.get('voiceScanDwell'));
  const dwellNow = useRef(dwell);
  dwellNow.current = dwell;
  const [scanning, setScanning] = useState(false);
  const [curId, setCurId] = useState<number | null>(null);
  const [stopped, setStopped] = useState<{ text: string; at: number } | null>(null);
  const run = useRef<Run | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const putDwell = (s: number) => {
    const v = VS.cleanDwell(s);
    setDwell(v);
    P.put('voiceScanDwell', v);
  };
  const stop = (why: VS.Stop | null) => {
    run.current = null;
    setScanning(false);
    setCurId(null);
    setStopped(why ? { text: VS.stopText(why), at: Date.now() } : null);
  };
  const step = (r: Run) => {
    const s = VS.nextStation(listed(), r.cur);
    if (!s) return;
    spotsctl.tuneSelected(SG.tuneHz(s.hz, useStore.getState().spotCfg.sig, spotsctl.stepNow()), SG.modeOf(s));
    r.cur = { id: s.id, hz: s.hz };
    // (the dial as just sent, or as it was if the tune was refused)
    r.setHz = tune.dialOf(r.rx);
    r.setAt = performance.now();
    setCurId(s.id);
  };
  const why = (r: Run): VS.Stop | null => {
    const st = useStore.getState();
    return VS.stopReason({
      stations: listed().length,
      selected: st.selectedRx,
      rx: r.rx,
      keyed: !!st.tx?.keyed,
      locked: !!st.locked[r.rx],
      dialHz: tune.dialOf(r.rx),
      setHz: r.setHz,
      sinceSetMs: performance.now() - r.setAt,
    });
  };
  const start = () => {
    const rx = useStore.getState().selectedRx;
    if (rx === null) return stop('no-rx');
    const r: Run = { rx, cur: null, setHz: tune.dialOf(rx), setAt: performance.now() };
    const w = why(r);
    if (w) return stop(w);
    run.current = r;
    setScanning(true);
    setStopped(null);
    step(r);
  };
  useEffect(() => {
    if (!scanning) return;
    const t = setInterval(() => {
      const r = run.current;
      if (!r) return;
      const w = why(r);
      if (w) return stop(w);
      if (VS.stepDue(performance.now() - r.setAt, dwellNow.current)) step(r);
    }, 500);
    return () => clearInterval(t);
    // (why, step and stop read the store and refs, not the render's values)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scanning]);
  // (the station scanned kept in view in the list)
  useEffect(() => {
    if (curId === null) return;
    listRef.current?.querySelector<HTMLElement>('.vs-row.scan')?.scrollIntoView?.({ block: 'nearest' });
  }, [curId]);
  const scanBlocked =
    bound === null ? 'No radio taken' : selected === null ? 'Select a receiver to scan with' : keyed ? 'Not while transmitting' : n === 0 ? 'Nothing heard to scan' : undefined;
  const stoppedNow = !scanning && stopped && Date.now() - stopped.at < STOPPED_SHOWN_MS ? stopped.text : '';
  return (
    <section className="rxp vs-panel" aria-label="Voice scan">
      <div className="vs-head">
        <span className="dim" role="status">
          {bound === null ? 'No radio taken' : !scan ? 'Listening…' : `${n} heard`}
          {stoppedNow && ` · scan stopped: ${stoppedNow}`}
        </span>
        <Toggle on={voiceOn} label="Mark in panes" title="Voice spots in the panes for what's listed here (Spots → Voice)" onChange={(v) => spotsctl.setCfg({ voice: v })} />
      </div>
      <div className="vs-head">
        <label className="vs-range" title="Only voice this far over the noise, at least, at its best in the last three minutes (double-click: 10 dB)">
          Min SNR
          <input type="range" min={0} max={30} step={1} value={c.minSnrDb} aria-label="Min SNR" onChange={(e) => put({ minSnrDb: Number(e.target.value) })} onDoubleClick={() => put({ minSnrDb: SG.SIG_DEFAULTS.minSnrDb })} />
          <span className="dim">{c.minSnrDb} dB</span>
        </label>
        <Toggle on={c.phoneOnly} label="Phone only" title="Only the band plan's phone segments (else anywhere in its amateur bands, to their edges)" onChange={(v) => put({ phoneOnly: v })} />
      </div>
      <div className="vs-head">
        <Toggle
          on={scanning}
          label="Scan"
          title="Tune the selected receiver to each station listed in turn, low to high, staying on each for the dwell, then round again from the first. It stops when nothing is listed, no receiver is selected, the radio transmits, or you tune the receiver yourself"
          blocked={scanBlocked}
          onChange={(v) => (v ? start() : stop(null))}
        />
        <label className="vs-range" title="How long Scan stays on each station (double-click: 8 s)">
          Dwell
          <input type="range" min={VS.DWELL_MIN_S} max={VS.DWELL_MAX_S} step={1} value={dwell} aria-label="Dwell" onChange={(e) => putDwell(Number(e.target.value))} onDoubleClick={() => putDwell(VS.DWELL_DEFAULT_S)} />
          <span className="dim">{dwell} s</span>
        </label>
      </div>
      {/* (a fixed height, six stations and their band's name, scrolling past that: the panels below don't move as
          stations come and go) */}
      <div className="vs-list" ref={listRef}>
      {bound === null && <p className="dim vs-note">The scan reads the radio's receivers: take a radio.</p>}
      {bound !== null && scan && !scan.covered.length && <p className="dim vs-note">Nothing to scan: no pane or receiver on the radio is using a DDC.</p>}
      {groups.map((g) => (
        <div key={g.band} className="vs-band">
          <div className="vs-band-name">{bandName(g.band)}</div>
          {g.list.map((s) => (
            <button
              key={s.id}
              className={`vs-row ${age(s) > 30_000 ? 'quiet' : ''} ${scanning && s.id === curId ? 'scan' : ''}`}
              aria-current={scanning && s.id === curId ? 'true' : undefined}
              title={`${SG.kindName(s)} ${SG.modeOf(s)}, ${SG.widthText(s.widthHz)} wide, ${Math.round(s.snrDb)} dB over the noise; first heard ${ago(Number(scan!.nowMs) - Number(s.firstMs))} ago. Click to tune`}
              onClick={() => spotsctl.tuneSelected(SG.tuneHz(s.hz, c, spotsctl.stepNow()), SG.modeOf(s))}
            >
              <span className="vs-hz">{khz(s.hz)}</span>
              <span className="vs-mode">{SG.modeOf(s)}</span>
              <span className="vs-s">{s.label}</span>
              <span className="vs-snr dim">{Math.round(s.snrDb)} dB</span>
              <span className="vs-age dim">{age(s) < 3000 ? 'now' : ago(age(s))}</span>
            </button>
          ))}
        </div>
      ))}
      {bound !== null && scan && missing.length > 0 && (
        <p className="dim vs-note" title="Put a pane or a receiver on a band (a DDC on it) for the scan to hear it">
          Not covered now: {missing.map(bandName).join(', ')}
        </p>
      )}
      </div>
    </section>
  );
}
