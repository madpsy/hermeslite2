// The E-Coder panel's part of the Controllers window: the drawing (live, and where a part is picked: a click, or
// pressing the key on the panel itself), the picked part's settings beside it, and how to connect it.

import { useEffect, useState } from 'react';
import { useStore } from '../store';
import * as E from '../engine/ecoder';
import * as Cat from '../engine/catalogue';
import * as ctl from './ctlctl';
import * as ecoderctl from './ecoderctl';
import { EcoderPanel } from './EcoderPanel';
import { BindingEditor } from './TargetPicker';

const KNOB = ['Left', 'Middle', 'Right'];

export function EcoderSection() {
  const cfg = useStore((s) => s.ecoder);
  const here = useStore((s) => s.ecoderHere);
  const server = useStore((s) => s.ctlServer);
  const [sel, setSel] = useState<E.Part | null>({ k: 'dial' });
  const [err, setErr] = useState('');
  // (a key pressed on the panel while the window is open picks it)
  useEffect(() => {
    ecoderctl.picked.fn = setSel;
    return () => void (ecoderctl.picked.fn = null);
  }, []);
  const put = (p: Partial<E.Settings>) => ecoderctl.setSettings(E.clean({ ...cfg, ...p }));
  const onServer = server?.devices.filter((d) => d.kind === 'ecoder') ?? [];
  const hid = ctl.hidSupported();
  return (
    <section className="ecs" aria-label="E-Coder panel">
      <div className="spots-row">
        <b>E-Coder panel</b>
        <span className="dim">{here ? `in this browser: ${here}` : onServer.length ? `on the server computer: ${onServer.map((d) => d.name + (d.applying ? ' (applied here)' : '')).join(', ')}` : 'none connected'}</span>
        <button className="btn" disabled={!hid} title="An Expert Electronics E-Coder panel plugged into this computer (the browser asks which)" onClick={() => void ctl.addEcoder().then((e) => setErr(e ?? ''))}>
          Add an E-Coder…
        </button>
        {err && <span className="spots-state closed">{err}</span>}
      </div>
      {!hid && <p className="spots-state closed">This browser has no WebHID (Chrome and Edge have it; Firefox and Safari don’t): an E-Coder plugged into this computer can’t be read here. One plugged into the server computer still works (below).</p>}
      <p className="dim ecs-help">
        Plug it into this computer (Chrome or Edge) or into the server computer, directly or through a powered hub: through an unpowered hub or dock it stops after a few seconds. The dial always tunes the selected receiver; click a part of the drawing (or press it on the panel) to set what it does. While this window is open the keys, pushes, footswitch and paddle only pick their part here.
      </p>
      <div className="ecs-main">
        <EcoderPanel cfg={cfg} sel={sel} onPick={setSel} />
        <div className="ecs-edit">{sel && <Editor part={sel} cfg={cfg} put={put} />}</div>
      </div>
    </section>
  );
}

function Editor({ part, cfg, put }: { part: E.Part; cfg: E.Settings; put: (p: Partial<E.Settings>) => void }) {
  switch (part.k) {
    case 'dial': {
      const d = cfg.dial;
      const set = (p: Partial<E.DialCfg>) => put({ dial: { ...d, ...p } });
      return (
        <>
          <h3>The VFO dial</h3>
          <p className="dim">Always tunes the selected receiver (256 pulses a turn).</p>
          <label className="ecs-row">
            Rate
            <select value={d.rate} onChange={(e) => set({ rate: e.target.value as E.DialRate })}>
              <option value="auto">By the mode (SSB ≈1 kHz a turn, CW ≈250 Hz)</option>
              <option value="hz">Hz a pulse</option>
              <option value="step">The receiver's step every few pulses</option>
            </select>
          </label>
          {d.rate === 'hz' && (
            <label className="ecs-row">
              Hz a pulse
              <input type="number" min={1} max={1000} value={d.hz} onChange={(e) => set({ hz: Number(e.target.value) })} />
              <span className="dim">{d.hz * 256 >= 1000 ? `${((d.hz * 256) / 1000).toFixed(1)} kHz` : `${d.hz * 256} Hz`} a turn</span>
            </label>
          )}
          {d.rate === 'step' && (
            <label className="ecs-row">
              Pulses a step
              <input type="number" min={1} max={64} value={d.pulses} onChange={(e) => set({ pulses: Number(e.target.value) })} />
              <span className="dim">{Math.round(256 / d.pulses)} steps a turn</span>
            </label>
          )}
          <label className="ecs-row">
            Acceleration
            <select value={d.accel} onChange={(e) => set({ accel: e.target.value as E.Accel })}>
              <option value="off">Off</option>
              <option value="low">Low (a fast spin up to 4× further)</option>
              <option value="high">High (up to 10×)</option>
            </select>
          </label>
          <label className="ecs-row">
            <input type="checkbox" checked={d.invert} onChange={(e) => set({ invert: e.target.checked })} /> The other way round
          </label>
          <LedEditor l="dial" cfg={cfg} put={put} />
        </>
      );
    }
    case 'knob': {
      const k = cfg.knobs[part.i]!;
      const set = (p: Partial<E.KnobCfg>) => put({ knobs: cfg.knobs.map((x, i) => (i === part.i ? { ...x, ...p } : x)) });
      return (
        <>
          <h3>{KNOB[part.i]} knob</h3>
          <div className="ecs-row">
            Turn
            <BindingEditor kind="knob" label={`${KNOB[part.i]} knob`} value={k.a} onChange={(t) => t && set({ a: t })} />
          </div>
          <label className="ecs-row">
            <input type="checkbox" checked={k.switches} onChange={(e) => set({ switches: e.target.checked })} /> Its push switches it between its first and second function
          </label>
          {k.switches ? (
            <div className="ecs-row">
              Second function
              <BindingEditor kind="knob" label={`${KNOB[part.i]} knob, second function`} value={k.b} onChange={(t) => t && set({ b: t })} />
              <span className="dim">{ecoderctl.secondOn(part.i) ? '(on now)' : ''}</span>
            </div>
          ) : (
            <div className="ecs-row">
              Push
              <BindingEditor kind="button" label={`${KNOB[part.i]} knob's push`} value={k.push} none="Nothing" onChange={(t) => set({ push: t })} />
            </div>
          )}
          <label className="ecs-row">
            <input type="checkbox" checked={k.invert} onChange={(e) => set({ invert: e.target.checked })} /> The other way round
          </label>
          <LedEditor l={(['green', 'red', 'orange'] as const)[part.i]!} cfg={cfg} put={put} />
        </>
      );
    }
    case 'key': {
      const n = part.n;
      const k = cfg.keys[n - 1]!;
      const set = (p: Partial<E.KeyCfg>) => put({ keys: cfg.keys.map((x, i) => (i === n - 1 ? { ...x, ...p } : x)) });
      const shift = cfg.shift === n;
      return (
        <>
          <h3>Key {n}</h3>
          <label className="ecs-row">
            <input type="checkbox" checked={shift} onChange={(e) => put({ shift: e.target.checked ? n : 0 })} /> This key is Shift (held, every other key does its second action)
          </label>
          {!shift && (
            <>
              <div className="ecs-row">
                Press
                <BindingEditor kind="button" label={`Key ${n}`} value={k.a} none="Nothing" onChange={(t) => set({ a: t })} />
              </div>
              <div className="ecs-row">
                Held (600 ms)
                <BindingEditor kind="button" label={`Key ${n} held`} value={k.hold ?? null} none="Nothing more" onChange={(t) => set({ hold: t })} />
              </div>
              {cfg.shift > 0 && (
                <div className="ecs-row">
                  With Shift
                  <BindingEditor kind="button" label={`Key ${n} with Shift`} value={k.b} none="As without" onChange={(t) => set({ b: t })} />
                </div>
              )}
            </>
          )}
          <label className="ecs-row">
            Its label
            <input type="text" maxLength={12} placeholder={shift ? 'SHIFT' : Cat.shortLabel(k.a)} value={k.label} onChange={(e) => set({ label: e.target.value.toUpperCase() })} />
            <span className="dim">(what your paper insert says; empty: the binding's name)</span>
          </label>
        </>
      );
    }
    case 'led':
      return <LedEditor l={part.l} cfg={cfg} put={put} title />;
    case 'backlight':
      return (
        <>
          <h3>Backlight</h3>
          <label className="ecs-row">
            Lit
            <select value={cfg.backlight} onChange={(e) => put({ backlight: e.target.value as E.Backlight })}>
              <option value="off">Never</option>
              <option value="on">Always</option>
              <option value="connected">While connected to a radio</option>
              <option value="visible">While this page is visible</option>
            </select>
          </label>
        </>
      );
    case 'foot':
      return (
        <>
          <h3>Footswitch</h3>
          <div className="ecs-row">
            Press
            <BindingEditor kind="button" label="Footswitch" value={cfg.foot} none="Nothing" onChange={(t) => put({ foot: t })} />
          </div>
          <p className="dim">PTT keys as the page's own PTT does (CW: the key), with its rules and protections; it is let go when the panel goes, the page hides or closes, or the connection drops, and never keys again by itself. On the server computer the server keys from it (CW at once; a voice mode through the page applying the panel).</p>
        </>
      );
    case 'paddle':
      return (
        <>
          <h3>Paddle</h3>
          <label className="ecs-row">
            Keyer
            <select value={cfg.paddle.mode} onChange={(e) => put({ paddle: { ...cfg.paddle, mode: e.target.value as E.PaddleMode } })}>
              <option value="iambicB">Iambic B</option>
              <option value="iambicA">Iambic A</option>
              <option value="straight">Straight key (the dot contact)</option>
            </select>
          </label>
          <label className="ecs-row">
            <input type="checkbox" checked={cfg.paddle.swap} onChange={(e) => put({ paddle: { ...cfg.paddle, swap: e.target.checked } })} /> Dot and dash swapped
          </label>
          <p className="dim">At the CW speed and weight set in the transmitter's keyer. Plugged into this computer, CW crosses the network to the server: its timing then depends on the network (the server plays the edges at their spacing, a lead behind). Plugged into the server computer, the server keys it itself. Let go when the panel goes, the page hides or the connection drops.</p>
        </>
      );
  }
}

function LedEditor({ l, cfg, put, title }: { l: E.Led; cfg: E.Settings; put: (p: Partial<E.Settings>) => void; title?: boolean }) {
  const c = cfg.leds[l];
  const set = (p: Partial<E.LedCfg>) => put({ leds: { ...cfg.leds, [l]: { ...c, ...p } } });
  const name = { green: 'Green LED', red: 'Red LED', orange: 'Orange LED', dial: "The dial's ring" }[l];
  return (
    <>
      {title ? <h3>{name}</h3> : <h4>{name}</h4>}
      <label className="ecs-row">
        Shows
        <select value={c.what} onChange={(e) => set({ what: e.target.value as E.LedWhat })}>
          {E.LED_WHATS.map((w) => (
            <option key={w.v} value={w.v}>
              {w.label}
            </option>
          ))}
        </select>
      </label>
      <label className="ecs-row">
        <input type="checkbox" checked={c.blink} onChange={(e) => set({ blink: e.target.checked })} /> Blinks (instead of steady)
      </label>
    </>
  );
}
