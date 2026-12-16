// SO2R, two windows: the top bar's chip (TX and RX focus as this window sees them, flashing while the other radio is
// on the air) and the SO2R window: TX1/TX2 (which radio may transmit: never keys, refused while the other is on the
// air), the six RX focus choices, and the settings (radio 1 and radio 2, OTRSP for a contest program).

import { useEffect, useState } from 'react';
import { notify, useStore } from '../store';
import * as S from '../engine/so2r';

const mac = (m: Uint8Array) => Array.from(m, (b) => b.toString(16).padStart(2, '0')).join(':');

export function So2rButton() {
  const s = useStore((x) => x.so2r);
  const set = useStore((x) => x.set);
  const c = S.chip(s);
  if (!c)
    return (
      <button className="btn so2r-btn off" title="SO2R: two radios, each in a window of its own, one transmitter (off: set it up here)" aria-label="SO2R" onClick={() => set({ so2rOpen: true })}>
        <span className="so2r-tag">SO2R</span>
      </button>
    );
  return (
    <button
      className={`btn so2r-btn ${c.hasTx ? 'has-tx' : ''} ${c.otherTx ? 'other-tx' : ''} ${c.meTx ? 'me-tx' : ''}`}
      title={c.title}
      aria-label={`SO2R: ${c.text}${c.otherTx ? ', the other radio is transmitting' : ''}`}
      onClick={() => set({ so2rOpen: true })}
    >
      <span className="so2r-tag">SO2R</span>
      <span className="so2r-focus">{c.text}</span>
      {c.otherTx && <span className="so2r-other">R{S.other(s!.me)} ON AIR</span>}
    </button>
  );
}

export function So2rDialog() {
  const open = useStore((s) => s.so2rOpen);
  return open ? <Dialog /> : null;
}

function Dialog() {
  const set = useStore((s) => s.set);
  const s = useStore((x) => x.so2r);
  const radios = useStore((x) => x.radios);
  const full = useStore((x) => x.access) === 'full';
  const [cfg, setCfg] = useState<S.Config | null>(null);
  const [err, setErr] = useState('');
  useEffect(() => {
    S.loadConfig().then(setCfg, (e: Error) => setErr(e.message));
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ so2rOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [set]);
  const on = !!s?.enabled;
  const can = full && on;
  const save = (c: S.Config) =>
    S.saveConfig(c).then(
      (x) => (setCfg(x), setErr('')),
      (e: Error) => setErr(e.message),
    );
  const focus = (f: Parameters<typeof S.focus>[0]) => S.focus(f).catch((e: Error) => notify(`SO2R: ${e.message}`));
  const name = (n: 1 | 2) => (n === 1 ? s?.radio1 : s?.radio2) || `radio ${n}`;
  const held = (n: 1 | 2) => (n === 1 ? s?.radio1Held : s?.radio2Held);
  const busy = !!s?.transmitting;
  const choices = radios.map((r) => ({ mac: mac(r.mac), name: r.name || mac(r.mac) }));

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ so2rOpen: false })}>
      <section className="picker so2r" role="dialog" aria-label="SO2R">
        <header>
          <h2>SO2R</h2>
          <span className="dim" role="status">
            {!on ? 'off' : s!.me ? `this window: radio ${s!.me}` : "this window's radio isn't one of the pair"}
          </span>
          <button className="btn" aria-label="Close" onClick={() => set({ so2rOpen: false })}>
            ✕
          </button>
        </header>
        <div className="so2r-body">
          {on && (
            <>
              <div className="so2r-radios">
                {([1, 2] as const).map((n) => (
                  <div key={n} className={`so2r-radio ${s!.txFocus === n ? 'focus' : ''} ${s!.transmitting === n ? 'onair' : ''} ${s!.me === n ? 'me' : ''}`}>
                    <div className="so2r-rname">
                      Radio {n}: {name(n)}
                      {s!.me === n && <span className="dim"> (this window)</span>}
                    </div>
                    <div className="dim">{s!.transmitting === n ? 'transmitting' : held(n) ? 'open in a window' : 'not open in any window'}</div>
                  </div>
                ))}
              </div>
              <div className="so2r-row" role="group" aria-label="TX focus">
                <span className="so2r-label">TX focus</span>
                {([1, 2] as const).map((n) => (
                  <button
                    key={n}
                    className={`btn ${s!.txFocus === n ? 'primary' : ''}`}
                    aria-pressed={s!.txFocus === n}
                    disabled={!can || busy}
                    title={busy ? 'Not while a radio is transmitting' : `Radio ${n} may transmit; radio ${S.other(n)} is refused (this never keys)`}
                    onClick={() => void focus({ tx: n })}
                  >
                    TX{n}
                  </button>
                ))}
              </div>
              <div className="so2r-row" role="group" aria-label="RX focus">
                <span className="so2r-label">RX focus</span>
                {S.RX_MODES.map((m) => (
                  <button key={m} className={`btn ${s!.rx === m ? 'primary' : ''}`} aria-pressed={s!.rx === m} disabled={!can} title={S.RX_TEXT[m]} onClick={() => void focus({ rx: m })}>
                    {m}
                  </button>
                ))}
              </div>
              <p className="dim so2r-note">
                {S.RX_TEXT[(s!.rx as S.RxMode) in S.RX_TEXT ? (s!.rx as S.RxMode) : 'RX1']}. Each window plays its own radio: open both on the same headset.
                {full ? '' : ' Sign in to change the focus.'}
              </p>
            </>
          )}
          {cfg && (
            <fieldset className="so2r-cfg" disabled={!full}>
              <legend>Settings</legend>
              <label className="so2r-row">
                <input type="checkbox" checked={cfg.enabled} onChange={(e) => void save({ ...cfg, enabled: e.target.checked })} />
                On: two radios, each in a window (a session) of its own, one transmitter at a time
              </label>
              {(['radio1', 'radio2'] as const).map((k, i) => (
                <label key={k} className="so2r-row">
                  <span className="so2r-label">Radio {i + 1}</span>
                  <select value={cfg[k]} aria-label={`Radio ${i + 1}`} onChange={(e) => void save({ ...cfg, [k]: e.target.value })}>
                    <option value="">(choose)</option>
                    {choices.map((c) => (
                      <option key={c.mac} value={c.mac}>
                        {c.name}
                      </option>
                    ))}
                    {cfg[k] && !choices.some((c) => c.mac === cfg[k]) && <option value={cfg[k]}>{cfg[k]}</option>}
                  </select>
                </label>
              ))}
              <label className="so2r-row">
                <input type="checkbox" checked={cfg.otrsp} onChange={(e) => void save({ ...cfg, otrsp: e.target.checked })} />
                OTRSP for a contest program
                <span className="dim">
                  {!on || !cfg.otrsp ? '' : s?.otrsp ? `listening on port ${s.otrspPort}${s.otrspClients ? `, ${s.otrspClients} connected` : ''}` : s?.otrspError || (s?.otrspPort ? 'starting…' : 'off on the server (--otrsp off)')}
                </span>
              </label>
              <p className="dim so2r-note">
                The contest program connects to this server's address, port {s?.otrspPort || 60000}, by TCP (OTRSP: TX1/TX2, RX1, RX2, RX1S, RX2S, RX1R, RX2R, ?NAME, ?TX, ?RX). Changing the TX focus never transmits; while one radio
                transmits, every way the other has of keying is refused. AUX outputs aren't driven: band data for switching boxes comes from each radio's own open-collector pins (Radios).
              </p>
            </fieldset>
          )}
          {err && <p className="warn-text">{err}</p>}
        </div>
      </section>
    </div>
  );
}
