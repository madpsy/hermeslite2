// A phone's digital modes: over the whole page but for the row of groups, one tap from the pad. With nothing decoding,
// a mode and then a band start it. With a decoder running: its mode, band and slot at the top; then FT8, FT4 and
// FST4 as a phone has them (FtPhone.tsx), or the mode's own window (the one a desktop browser shows), its settings folded away
// behind ⋯. The decoder runs on whatever is shown.

import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { pageAwake } from '../engine/awake';
import * as G from '../engine/digi';
import * as D from '../engine/decoders/spec';
import { minutes } from '../engine/fst4wtx';
import { DIGITAL } from '../engine/phone';
import * as P from '../engine/prefs';
import { serverNow } from '../engine/clock';
import type { Speed } from '../engine/js8';
import * as vfo from '../engine/vfo';
import * as V from '../engine/vfos';
import { useStore } from '../store';
import { AddRxButton } from './AddRx';
import { DecoderWindow } from './DecoderWindow';
import * as decwin from './decwin';
import { useDigi } from './digictl';
import { useDock } from './Dock';
import { FtPhone } from './FtPhone';
import { Drum } from './Drum';
import { Pick } from './Pad';
import { FrequencyDisplay } from './Receiver';

export function PhoneDigital() {
  const on = useDock((s) => s.phone === DIGITAL);
  const decoding = useStore((s) => Object.keys(s.decoders).length > 0);
  useAwake(decoding);
  return on ? <Digital /> : null;
}

/** The phone's screen kept on while `on`. */
function useAwake(on: boolean): void {
  const lock = useRef<ReturnType<typeof pageAwake> | undefined>(undefined);
  useEffect(() => {
    lock.current ??= pageAwake();
    const a = lock.current;
    if (!a) return;
    a.set(on);
    const look = () => a.look();
    document.addEventListener('visibilitychange', look);
    return () => {
      document.removeEventListener('visibilitychange', look);
      a.set(false);
    };
  }, [on]);
}

/** While something is typed with the on-screen keyboard up: the part of the page left to be seen (the browsers slide
 * the page behind the keyboard rather than making it smaller), for the view to fit itself to. */
function useTyping(): CSSProperties | undefined {
  const [at, setAt] = useState<{ top: number; height: number } | null>(null);
  useEffect(() => {
    const vv = window.visualViewport;
    if (!vv) return;
    const look = () => {
      const up = G.keyboardUp(vv.height, document.documentElement.clientHeight, vv.scale);
      setAt((was) => (!up ? null : was && was.top === vv.offsetTop && was.height === vv.height ? was : { top: vv.offsetTop, height: vv.height }));
    };
    look();
    vv.addEventListener('resize', look);
    vv.addEventListener('scroll', look);
    return () => {
      vv.removeEventListener('resize', look);
      vv.removeEventListener('scroll', look);
    };
  }, []);
  return at ? { position: 'fixed', left: 0, right: 0, bottom: 'auto', ...at } : undefined;
}

function Digital() {
  const typing = useTyping();
  const decoders = useStore((s) => s.decoders);
  const receivers = useStore((s) => s.receivers);
  const sel = useStore((s) => s.selectedRx);
  const { rx: chosen, pick } = useDigi();
  const all = Object.keys(receivers).map(Number);
  const ids = Object.keys(decoders).map(Number).filter((id) => receivers[id]);
  const rx = G.current(ids, chosen, sel);
  const spec = rx === null ? undefined : decoders[rx];
  if (rx === null || !spec || pick) return <Modes rx={pick && rx !== null ? rx : sel ?? all[0] ?? null} running={spec} />;
  return (
    <section className={`digi ${typing ? 'typing' : ''}`} style={typing} aria-label={`${D.label(spec)} on ${V.letter(all, rx)}`}>
      {ids.length > 1 && (
        <nav className="digi-rxs" aria-label="Decoding">
          {ids.map((id) => (
            <button key={id} type="button" className={id === rx ? 'on' : ''} aria-current={id === rx ? 'true' : undefined} onClick={() => useDigi.setState({ rx: id })}>
              {V.letter(all, id)} · {D.label(decoders[id]!)}
            </button>
          ))}
        </nav>
      )}
      {spec.kind === 'ft' ? <FtPhone key={rx} rx={rx} spec={spec} /> : <Other key={rx} rx={rx} spec={spec} />}
    </section>
  );
}

/** The modes, and the bands of the one chosen: a band starts it there. */
function Modes({ rx, running }: { rx: number | null; running?: D.DecoderSpec }) {
  const r = useStore((s) => (rx === null ? undefined : s.receivers[rx]));
  const [mode, setMode] = useState<D.AnyMode>(() => (running ? D.modeOf(running) : P.get('digiMode')));
  const back = () => useDigi.setState({ pick: false });
  const start = (hz?: number) => {
    if (rx === null) return;
    P.put('digiMode', mode);
    useDigi.setState({ rx, pick: false });
    // (the one running, where it is: back to it)
    if (running && hz === undefined && D.modeOf(running) === mode) return;
    decwin.attach(rx, mode, hz);
  };
  const m = G.MODES.find((x) => x.id === mode)!;
  return (
    <section className="digi digi-modes" aria-label="Digital modes">
      <header className="phone-head">
        <b>Digital modes</b>
        {running && (
          <button type="button" aria-label={`Back to ${D.label(running)}`} onClick={back}>
            ✕
          </button>
        )}
      </header>
      <div className="digi-scroll">
        {rx === null || !r ? (
          <div className="digi-none">
            <p>There’s no receiver to decode with.</p>
            <AddRxButton />
          </div>
        ) : (
          <>
            <div className="digi-modelist" role="radiogroup" aria-label="Mode">
              {G.MODES.map((x) => (
                <button key={x.id} type="button" role="radio" aria-checked={x.id === mode} className={x.id === mode ? 'on' : ''} onClick={() => setMode(x.id)}>
                  <b>{x.name}</b>
                  <span>{x.about}</span>
                </button>
              ))}
            </div>
            <div className="digi-bands" role="group" aria-label={`${m.name}: where`}>
              {G.dials(mode).map((d) => (
                <button key={d.hz} type="button" onClick={() => start(d.hz)}>
                  <b>{d.band}</b>
                  <span>{d.mhz}</span>
                </button>
              ))}
              <button type="button" className="here" onClick={() => start()}>
                <b>{G.dials(mode).length ? 'Here' : `Start ${m.name}`}</b>
                <span>{(vfo.rxHz(r.params) / 1e6).toFixed(4)}</span>
              </button>
            </div>
            {running && (
              <button type="button" className="btn digi-stop" onClick={() => (back(), decwin.detach(rx))}>
                Stop {D.label(running)}
              </button>
            )}
          </>
        )}
      </div>
    </section>
  );
}

/** The top row: the mode (a tap: the others, or stop), where it is, the slot's seconds, and ⋯. */
export function DigiHead({ rx, spec, more, onMore, tune }: { rx: number; spec: D.DecoderSpec; more: boolean; onMore: () => void; tune: (hz: number) => void }) {
  const hz = useStore((s) => vfo.rxHz(s.receivers[rx]?.params));
  const mode = D.modeOf(spec);
  const dials = G.dials(mode);
  const at = G.onDial(mode, hz);
  const d = dials.find((x) => x.hz === at);
  // (only stations on the same period are heard)
  const period = spec.kind === 'fst4w' ? minutes(spec.opts.period) : spec.kind === 'ft' && D.isFst4(spec.opts.mode) ? `${D.fst4Period(spec.opts.mode)} s` : '';
  return (
    <header className="digi-head">
      <button type="button" className="digi-mode" aria-label={`${D.label(spec)}: change or stop`} onClick={() => useDigi.setState({ pick: true })}>
        {D.label(spec)}
        {period && <small> {period}</small>} <i aria-hidden="true">▾</i>
      </button>
      {spec.kind === 'cw' || spec.kind === 'rtty' ? (
        <FrequencyDisplay id={rx} hz={hz} />
      ) : (
        <Pick
          label="Band"
          text={d ? `${d.band} · ${d.mhz}` : `${(hz / 1e6).toFixed(4)} MHz`}
          value={at ?? 0}
          options={[...(at === null ? [{ v: 0, text: 'Band…' }] : []), ...dials.map((x) => ({ v: x.hz, text: `${x.band}  ${x.mhz} MHz` }))]}
          onChange={(v) => Number(v) && tune(Number(v))}
        />
      )}
      <Slot spec={spec} />
      <button type="button" className={`digi-more ${more ? 'on' : ''}`} aria-expanded={more} aria-label="Settings and more" onClick={onMore}>
        ⋯
      </button>
    </header>
  );
}

/** The seconds left of the slot, over how far through it is. */
function Slot({ spec }: { spec: D.DecoderSpec }) {
  const [now, setNow] = useState(() => serverNow());
  useEffect(() => {
    const t = window.setInterval(() => setNow(serverNow()), 250);
    return () => window.clearInterval(t);
  }, []);
  const s = G.slot(spec, now);
  if (!s) return null;
  return (
    <span className="digi-slot" role="timer" aria-label="The period">
      <i style={{ transform: `scaleX(${s.frac})` }} />
      <b>{s.left}</b>
    </span>
  );
}

/** A sheet up from the foot of the view. */
export function Drawer({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  return (
    <>
      <div className="digi-scrim" onClick={onClose} aria-hidden="true" />
      <section className="digi-drawer" role="dialog" aria-label={title}>
        <header className="phone-head">
          <b>{title}</b>
          <button type="button" aria-label="Close" onClick={onClose}>
            ✕
          </button>
        </header>
        <div className="digi-drawer-body">{children}</div>
      </section>
    </>
  );
}

/** Every mode but FT8, FT4 and FST4: its window, as it is, what isn't wanted all the time put away till ⋯. */
function Other({ rx, spec }: { rx: number; spec: D.DecoderSpec }) {
  const [more, setMore] = useState(false);
  const tune = (hz: number) => (spec.kind === 'sstv' ? decwin.tuneToSstv(rx, hz) : spec.kind === 'jtty' ? decwin.tuneToJtty(rx, hz) : spec.kind === 'packet' ? decwin.tuneToPacket(rx, hz) : decwin.tuneToDial(rx, hz));
  return (
    <>
      <DigiHead rx={rx} spec={spec} more={more} onMore={() => setMore(!more)} tune={tune} />
      {(spec.kind === 'cw' || spec.kind === 'rtty') && (
        <div className="digi-turn">
          <Drum id={rx} />
        </div>
      )}
      <div className={`digi-win ${spec.kind} ${more ? 'more' : ''}`}>
        <DecoderWindow rx={rx} />
      </div>
    </>
  );
}
