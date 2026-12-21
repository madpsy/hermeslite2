// The Voice scan panel: the voice the radio's signal scan hears in what its DDCs cover (single sideband and AM), by
// band, strongest first, a click tuning the selected receiver to one; what it shows (the least SNR, the phone
// segments only), whether Voice spots mark them in the panes, and which bands it can't hear now (no DDC on them).

import { useEffect, useMemo, useState } from 'react';
import { useStore } from '../store';
import * as SG from '../engine/sigscan';
import { at } from '../engine/bandplan';
import { Toggle } from './controls';
import * as spotsctl from './spotsctl';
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

export function VoiceScanPanel() {
  const scan = useStore((s) => s.scan);
  const plan = useStore((s) => s.bandPlan);
  const c = useStore((s) => s.spotCfg.sig);
  const voiceOn = useStore((s) => s.spotCfg.voice);
  const bound = useStore((s) => s.bound);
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
    return [...by.entries()].map(([band, list]) => ({ band, list: list.sort((a, b) => a.hz - b.hz) }));
  }, [scan, c, plan]);
  const missing = useMemo(() => SG.uncovered(scan, plan), [scan, plan]);
  const n = groups.reduce((a, g) => a + g.list.length, 0);
  const age = (s: ScanSignal) => (scan ? Number(scan.nowMs) - Number(s.lastMs) : 0);
  return (
    <section className="rxp vs-panel" aria-label="Voice scan">
      <div className="vs-head">
        <span className="dim" role="status">
          {bound === null ? 'No radio taken' : !scan ? 'Listening…' : `${n} heard`}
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
      {/* (a fixed height, six stations and their band's name, scrolling past that: the panels below don't move as
          stations come and go) */}
      <div className="vs-list">
      {bound === null && <p className="dim vs-note">The scan reads the radio's receivers: take a radio.</p>}
      {bound !== null && scan && !scan.covered.length && <p className="dim vs-note">Nothing to scan: no pane or receiver on the radio is using a DDC.</p>}
      {groups.map((g) => (
        <div key={g.band} className="vs-band">
          <div className="vs-band-name">{bandName(g.band)}</div>
          {g.list.map((s) => (
            <button
              key={s.id}
              className={`vs-row ${age(s) > 30_000 ? 'quiet' : ''}`}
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
