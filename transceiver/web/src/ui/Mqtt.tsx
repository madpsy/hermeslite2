// MQTT station automation: the window (on/off, the connection, the latest messages, the publish buttons, and the
// settings: broker, subscriptions, buttons, the built-in topics), and the displayed topics' values over the panes.
// The server is the client (server/src/mqtt): the password goes to it and never comes back.

import { useEffect, useState } from 'react';
import { notify, useStore } from '../store';
import { Toggle } from './controls';

export interface Sub {
  topic: string;
  display: boolean;
}
export interface Button {
  label: string;
  topic: string;
  payload: string;
}
export interface Config {
  enabled: boolean;
  host: string;
  port: number;
  user: string;
  tls: boolean;
  ca_file: string;
  client_id: string;
  prefix: string;
  subs: Sub[];
  buttons: Button[];
  pub_radio_state: boolean;
  pub_tx_state: boolean;
  pub_decodes: boolean;
  sub_cw_transmit: boolean;
  has_password?: boolean;
}

export const MAX_SUBS = 32;
export const MAX_BUTTONS = 12;

async function load(): Promise<Config> {
  const r = await fetch('/api/mqtt', { cache: 'no-store' });
  const j = (await r.json().catch(() => null)) as (Config & { error?: string }) | null;
  if (!r.ok) throw new Error(j?.error ?? `HTTP ${r.status}`);
  return j!;
}

/** The settings to the server; `newPassword` only when one was typed ("" clears it). */
export async function save(c: Config, newPassword?: string): Promise<Config> {
  const body: Record<string, unknown> = { ...c };
  delete body.has_password;
  if (newPassword !== undefined) body.new_password = newPassword;
  const r = await fetch('/api/mqtt', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  const j = (await r.json().catch(() => null)) as (Config & { error?: string }) | null;
  if (!r.ok) throw new Error(j?.error ?? `HTTP ${r.status}`);
  return j!;
}

async function press(button: number): Promise<void> {
  const r = await fetch('/api/mqtt/button', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ button }) });
  if (!r.ok) notify(`MQTT: ${((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? r.status}`);
}

export function MqttButton() {
  const s = useStore((x) => x.mqtt);
  const set = useStore((x) => x.set);
  return (
    <button
      className={`btn mqtt-btn ${s?.enabled ? (s.connected ? 'on' : 'warn') : ''}`}
      title={`MQTT station automation${s?.enabled ? `: ${s.status}` : ''}`}
      aria-label="MQTT"
      onClick={() => set({ mqttOpen: true })}
    >
      ⇄
    </button>
  );
}

/** The displayed topics' latest values, over the panes (the server's MQTT, every page). */
const NONE: never[] = [];

export function MqttDisplays() {
  // (a constant when there are none: a new [] each time would render for ever)
  const d = useStore((x) => x.mqtt?.displays ?? NONE);
  if (!d.length) return null;
  return (
    <div className="mqtt-displays" aria-label="MQTT values">
      {d.map((v) => (
        <span key={v.topic} className="mqtt-display" title={`${v.topic} (MQTT)`}>
          <span className="dim">{v.topic.split('/').slice(-2).join('/')}</span> {v.value}
        </span>
      ))}
    </div>
  );
}

export function MqttDialog() {
  const open = useStore((s) => s.mqttOpen);
  return open ? <Dialog /> : null;
}

function Dialog() {
  const set = useStore((s) => s.set);
  const st = useStore((s) => s.mqtt);
  const full = useStore((s) => s.access) === 'full';
  const [cfg, setCfg] = useState<Config | null>(null);
  const [pw, setPw] = useState<string | undefined>(undefined);
  const [err, setErr] = useState('');
  const [tab, setTab] = useState<'live' | 'broker' | 'subs' | 'buttons'>('live');
  useEffect(() => {
    if (full) load().then(setCfg, (e: Error) => setErr(e.message));
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ mqttOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [set, full]);
  const apply = (c: Config) =>
    save(c, pw).then(
      (x) => (setCfg(x), setPw(undefined), setErr('')),
      (e: Error) => setErr(e.message),
    );
  const sub = (i: number, p: Partial<Sub>) => cfg && setCfg({ ...cfg, subs: cfg.subs.map((s, j) => (j === i ? { ...s, ...p } : s)) });
  const btn = (i: number, p: Partial<Button>) => cfg && setCfg({ ...cfg, buttons: cfg.buttons.map((s, j) => (j === i ? { ...s, ...p } : s)) });

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ mqttOpen: false })}>
      <section className="picker mqtt" role="dialog" aria-label="MQTT">
        <header>
          <h2>MQTT</h2>
          <span className={`dim ${st?.enabled && !st.connected ? 'warn-text' : ''}`} role="status">
            {st?.enabled ? st.status : 'off'}
          </span>
          {full && cfg && <Toggle on={cfg.enabled} label="On" title="Connect to the broker (and again by itself after a drop, from 5 s up to a minute apart)" onChange={(v) => void apply({ ...cfg, enabled: v })} />}
          <button className="btn" aria-label="Close" onClick={() => set({ mqttOpen: false })}>
            ✕
          </button>
        </header>
        {!full ? (
          <p className="picker-empty">Sign in to use MQTT.</p>
        ) : (
          <>
            <nav className="mqtt-tabs" role="tablist">
              {(
                [
                  ['live', 'Messages'],
                  ['broker', 'Broker'],
                  ['subs', 'Subscriptions'],
                  ['buttons', 'Buttons'],
                ] as const
              ).map(([k, n]) => (
                <button key={k} role="tab" aria-selected={tab === k} className={`btn ${tab === k ? 'on' : ''}`} onClick={() => setTab(k)}>
                  {n}
                </button>
              ))}
            </nav>
            <div className="mqtt-body">
              {err && <p className="warn-text">{err}</p>}
              {tab === 'live' && (
                <>
                  {(st?.buttons.length ?? 0) > 0 && (
                    <div className="mqtt-btns">
                      {st!.buttons.map((b, i) => (
                        <button key={i} className="btn" disabled={!st?.connected} onClick={() => void press(i)}>
                          {b}
                        </button>
                      ))}
                    </div>
                  )}
                  <ul className="mqtt-log" aria-label="Messages">
                    {[...(st?.log ?? [])].reverse().map((l, i) => (
                      <li key={i} className={l.out ? 'out' : ''}>
                        <span className="dim">{new Date(Number(l.timeMs)).toISOString().slice(11, 19)}</span> {l.out ? '→' : '←'} <b>{l.topic}</b> {l.payload}
                      </li>
                    ))}
                    {!st?.log.length && <li className="dim">No messages yet{st?.connected ? '' : ' (not connected)'}.</li>}
                  </ul>
                </>
              )}
              {tab === 'broker' && cfg && (
                <div className="mqtt-form">
                  <label>Host</label>
                  <input value={cfg.host} spellCheck={false} onChange={(e) => setCfg({ ...cfg, host: e.target.value })} />
                  <label>Port</label>
                  <input type="number" min={1} max={65535} value={cfg.port} onChange={(e) => setCfg({ ...cfg, port: Math.max(1, Math.min(65535, Math.round(Number(e.target.value) || 1883))) })} />
                  <label>User</label>
                  <input value={cfg.user} autoComplete="off" spellCheck={false} onChange={(e) => setCfg({ ...cfg, user: e.target.value })} />
                  <label>Password</label>
                  <span className="mqtt-row">
                    <input type="password" autoComplete="new-password" value={pw ?? ''} placeholder={cfg.has_password ? '(kept by the server: type to change)' : '(none)'} onChange={(e) => setPw(e.target.value)} />
                    {cfg.has_password && (
                      <button className="btn" title="Forget the password" onClick={() => setPw('')}>
                        Clear
                      </button>
                    )}
                  </span>
                  <label>TLS</label>
                  <label className="mqtt-row">
                    <input type="checkbox" checked={cfg.tls} onChange={(e) => setCfg({ ...cfg, tls: e.target.checked, port: e.target.checked && cfg.port === 1883 ? 8883 : !e.target.checked && cfg.port === 8883 ? 1883 : cfg.port })} />
                    Use TLS
                  </label>
                  <label>CA certificate</label>
                  <input value={cfg.ca_file} spellCheck={false} placeholder="a PEM file on the server's computer (empty: the public CAs)" onChange={(e) => setCfg({ ...cfg, ca_file: e.target.value })} />
                  <label>Client id</label>
                  <input value={cfg.client_id} spellCheck={false} onChange={(e) => setCfg({ ...cfg, client_id: e.target.value })} />
                  <label>Prefix</label>
                  <input value={cfg.prefix} spellCheck={false} onChange={(e) => setCfg({ ...cfg, prefix: e.target.value })} />
                  <label>Published</label>
                  <span className="mqtt-col">
                    <label title={`JSON: radio, id, freq, mode, tx, connected (false when it's let go), max_power_w`}>
                      <input type="checkbox" checked={cfg.pub_radio_state} onChange={(e) => setCfg({ ...cfg, pub_radio_state: e.target.checked })} /> {cfg.prefix}/radio/state
                    </label>
                    <label title="JSON: radio, id, keyed, ptt, tune, fwd_w, swr, refused, reason, cw_pending">
                      <input type="checkbox" checked={cfg.pub_tx_state} onChange={(e) => setCfg({ ...cfg, pub_tx_state: e.target.checked })} /> {cfg.prefix}/tx/state
                    </label>
                    <label title="JSON, one a decode: mode, dial_hz, time_ms, snr, dt, freq_hz, message (WSPR: line), skimmer">
                      <input type="checkbox" checked={cfg.pub_decodes} onChange={(e) => setCfg({ ...cfg, pub_decodes: e.target.checked })} /> {cfg.prefix}/decode
                    </label>
                  </span>
                  <label>Taken</label>
                  <span className="mqtt-col">
                    <label title='Transmits CW: {"text":"de N0CALL","speed_wpm":28,"radio":"name"} (or the text alone). Sent by the page serving the radio&#39;s CAT, with its checks; the answer on {prefix}/cw/result'>
                      <input type="checkbox" checked={cfg.sub_cw_transmit} onChange={(e) => setCfg({ ...cfg, sub_cw_transmit: e.target.checked })} /> {cfg.prefix}/cw/transmit <span className="warn-text">transmits</span>
                    </label>
                    <span className="dim">
                      {cfg.prefix}/antenna/name/&lt;radio&gt; and {cfg.prefix}/antenna/names: the radios' antenna names (always)
                    </span>
                  </span>
                </div>
              )}
              {tab === 'subs' && cfg && (
                <div className="mqtt-table">
                  {cfg.subs.map((s, i) => (
                    <span key={i} className="mqtt-row">
                      <input className="mqtt-topic" value={s.topic} placeholder="rotator/pos (+ and # allowed)" spellCheck={false} onChange={(e) => sub(i, { topic: e.target.value })} />
                      <label title="Its latest value over the panadapter">
                        <input type="checkbox" checked={s.display} onChange={(e) => sub(i, { display: e.target.checked })} /> Display
                      </label>
                      <button className="btn" aria-label="Remove" onClick={() => setCfg({ ...cfg, subs: cfg.subs.filter((_, j) => j !== i) })}>
                        ✕
                      </button>
                    </span>
                  ))}
                  <button className="btn" disabled={cfg.subs.length >= MAX_SUBS} onClick={() => setCfg({ ...cfg, subs: [...cfg.subs, { topic: '', display: true }] })}>
                    Add
                  </button>
                </div>
              )}
              {tab === 'buttons' && cfg && (
                <div className="mqtt-table">
                  {cfg.buttons.map((b, i) => (
                    <span key={i} className="mqtt-row">
                      <input className="mqtt-label" value={b.label} placeholder="Label" maxLength={24} onChange={(e) => btn(i, { label: e.target.value })} />
                      <input className="mqtt-topic" value={b.topic} placeholder="topic" spellCheck={false} onChange={(e) => btn(i, { topic: e.target.value })} />
                      <input className="mqtt-payload" value={b.payload} placeholder="payload" spellCheck={false} onChange={(e) => btn(i, { payload: e.target.value })} />
                      <button className="btn" aria-label="Remove" onClick={() => setCfg({ ...cfg, buttons: cfg.buttons.filter((_, j) => j !== i) })}>
                        ✕
                      </button>
                    </span>
                  ))}
                  <button className="btn" disabled={cfg.buttons.length >= MAX_BUTTONS} onClick={() => setCfg({ ...cfg, buttons: [...cfg.buttons, { label: '', topic: '', payload: '' }] })}>
                    Add
                  </button>
                </div>
              )}
              {tab !== 'live' && cfg && (
                <div className="confirm-foot">
                  <button className="btn primary" onClick={() => void apply(cfg)}>
                    Apply
                  </button>
                </div>
              )}
            </div>
          </>
        )}
      </section>
    </div>
  );
}
