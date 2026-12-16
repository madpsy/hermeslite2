// The E-Coder panel drawn front on, live: keys pressed, knobs and the dial turned, the LEDs, the dial's ring and the
// backlight as the panel shows them now, the footswitch and paddle (jacks at its back) beside it. A click on a part
// picks it for its settings. It only shows: nothing here keys anything. Drawn only while the Controllers window is
// open, and only when something changes (no loop of its own).

import { useEffect, useState, useSyncExternalStore } from 'react';
import * as E from '../engine/ecoder';
import * as Cat from '../engine/catalogue';
import * as ecoderctl from './ecoderctl';

const FRESH_MS = 1000;
const KNOB_DEG = 15;

export function EcoderPanel({ cfg, sel, onPick }: { cfg: E.Settings; sel: E.Part | null; onPick: (p: E.Part) => void }) {
  const s = useSyncExternalStore(
    (f) => ecoderctl.live.subscribe(f),
    () => ecoderctl.live.s,
    () => ecoderctl.live.s,
  );
  // (the last move's figure goes after a moment: one redraw then)
  const [, setExpired] = useState(0);
  const lastAt = Math.max(s.last?.at ?? 0, s.tuned?.at ?? 0);
  useEffect(() => {
    if (!lastAt) return;
    const t = setTimeout(() => setExpired((n) => n + 1), FRESH_MS + 50);
    return () => clearTimeout(t);
  }, [lastAt]);
  const now = performance.now();
  const isSel = (p: E.Part) => !!sel && E.partId(sel) === E.partId(p);
  const back = !!(s.out & E.OUT.backlight);
  const part = (p: E.Part, label: string) => ({
    role: 'button',
    tabIndex: 0,
    'aria-label': label,
    'aria-pressed': isSel(p),
    className: `ec-part ${isSel(p) ? 'sel' : ''} ${E.pressed(p, s.word) ? 'down' : ''}`,
    onClick: () => onPick(p),
    onKeyDown: (e: React.KeyboardEvent) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        onPick(p);
      }
    },
  });
  const knobNames = ['Left', 'Middle', 'Right'];
  const ledNames: Record<E.Led, string> = { green: 'Green LED', red: 'Red LED', orange: 'Orange LED', dial: "The dial's ring" };
  return (
    <svg className={`ecoder ${back ? 'backlit' : ''}`} viewBox={`0 0 ${E.PANEL.w} ${E.PANEL.h + 44}`} role="group" aria-label={`E-Coder panel${s.source ? ` (live, ${s.source === 'browser' ? "this browser's" : "the server's"})` : ''}`}>
      <path
        {...part({ k: 'backlight' }, `Backlight: ${back ? 'on' : 'off'}`)}
        className={`ec-body ${isSel({ k: 'backlight' }) ? 'sel' : ''}`}
        d={`M44 6 H356 Q366 6 368 16 L394 ${E.PANEL.h - 14} Q396 ${E.PANEL.h - 2} 384 ${E.PANEL.h - 2} H16 Q4 ${E.PANEL.h - 2} 6 ${E.PANEL.h - 14} L32 16 Q34 6 44 6 Z`}
      />
      {(['green', 'red', 'orange'] as const).map((l) => {
        const on = E.lightOn({ k: 'led', l }, s.out);
        return (
          <g key={l} {...part({ k: 'led', l }, `${ledNames[l]}: ${E.LED_WHATS.find((w) => w.v === cfg.leds[l].what)?.label}, ${on ? 'lit' : 'dark'}`)}>
            <circle cx={E.LED_AT[l].x} cy={E.LED_AT[l].y} r={9} className="ec-hit" />
            <circle cx={E.LED_AT[l].x} cy={E.LED_AT[l].y} r={5} className="ec-led" style={on ? { fill: E.LED_COLOUR[l], filter: `drop-shadow(0 0 4px ${E.LED_COLOUR[l]})` } : undefined} />
          </g>
        );
      })}
      {E.KNOB_AT.map((at, i) => {
        const k = cfg.knobs[i]!;
        const two = k.switches && ecoderctl.secondOn(i);
        const fn = two ? k.b : k.a;
        const fresh = s.last && s.last.i === i && now - s.last.at < FRESH_MS ? s.last.delta : 0;
        return (
          <g key={i} {...part({ k: 'knob', i }, `${knobNames[i]} knob: ${Cat.boundLabel(fn)}${two ? ' (second function)' : ''}`)}>
            <circle cx={at.x} cy={at.y} r={21} className="ec-knob" />
            <g className="ec-rot" style={{ transform: `rotate(${s.knobs[i]! * KNOB_DEG}deg)`, transformOrigin: `${at.x}px ${at.y}px` }}>
              <circle cx={at.x} cy={at.y} r={13} className="ec-cap" />
              <line x1={at.x} y1={at.y - 4} x2={at.x} y2={at.y - 12} className="ec-pointer" />
            </g>
            <text x={at.x} y={at.y + 33} className={`ec-small ${two ? 'two' : ''}`}>
              {Cat.shortLabel(fn)}
            </text>
            {fresh !== 0 && (
              <text x={at.x + 26} y={at.y - 14} className="ec-delta">
                {fresh > 0 ? `+${fresh}` : `−${-fresh}`}
              </text>
            )}
          </g>
        );
      })}
      {Object.entries(E.KEY_AT).map(([ns, at]) => {
        const n = Number(ns);
        const k = cfg.keys[n - 1]!;
        const shift = cfg.shift === n;
        const name = shift ? 'SHIFT' : k.label || Cat.shortLabel(k.a) || '—';
        const p: E.Part = { k: 'key', n };
        const down = E.pressed(p, s.word);
        const w = E.KEY_W;
        return (
          <g key={n} {...part(p, `Key ${n}: ${shift ? 'Shift' : k.a ? Cat.boundLabel(k.a) : 'nothing'}${k.b && cfg.shift && !shift ? `; with Shift: ${Cat.boundLabel(k.b)}` : ''}`)}>
            <rect x={at.x - w / 2} y={at.y - w / 2 + (down ? 2 : 0)} width={w} height={w} rx={4} className="ec-key" />
            <text x={at.x} y={at.y + (down ? 2 : 0) + (k.b && cfg.shift && !shift ? -2 : 3)} className="ec-keytext">
              {name}
            </text>
            {k.b && cfg.shift > 0 && !shift && (
              <text x={at.x} y={at.y + (down ? 2 : 0) + 12} className="ec-keytext two">
                {Cat.shortLabel(k.b)}
              </text>
            )}
          </g>
        );
      })}
      <g {...part({ k: 'dial' }, `The VFO dial: tunes the selected receiver; its ring ${E.lightOn({ k: 'dial' }, s.out) ? 'lit' : 'dark'}`)}>
        <circle cx={E.DIAL_AT.x} cy={E.DIAL_AT.y} r={E.DIAL_AT.r + 7} className="ec-ring" style={E.lightOn({ k: 'dial' }, s.out) ? { stroke: E.LED_COLOUR.dial, filter: `drop-shadow(0 0 5px ${E.LED_COLOUR.dial})` } : undefined} />
        <circle cx={E.DIAL_AT.x} cy={E.DIAL_AT.y} r={E.DIAL_AT.r} className="ec-dial" />
        <g className="ec-rot" style={{ transform: `rotate(${(s.dial * 360) / 256}deg)`, transformOrigin: `${E.DIAL_AT.x}px ${E.DIAL_AT.y}px` }}>
          <circle cx={E.DIAL_AT.x} cy={E.DIAL_AT.y - E.DIAL_AT.r + 10} r={4} className="ec-dimple" />
        </g>
        <circle cx={E.DIAL_AT.x} cy={E.DIAL_AT.y} r={12} className="ec-hub" />
        {s.tuned && now - s.tuned.at < FRESH_MS * 1.5 && (
          <text x={E.DIAL_AT.x} y={E.DIAL_AT.y + 30} className="ec-delta mid">
            {s.tuned.hz > 0 ? '+' : s.tuned.hz < 0 ? '−' : ''}
            {Math.abs(s.tuned.hz) >= 1000 ? `${(Math.abs(s.tuned.hz) / 1000).toFixed(2)} kHz` : `${Math.abs(s.tuned.hz)} Hz`}
          </text>
        )}
      </g>
      <g {...part({ k: 'foot' }, `Footswitch: ${cfg.foot ? Cat.boundLabel(cfg.foot) : 'nothing'}${E.pressed({ k: 'foot' }, s.word) ? ', pressed' : ''}`)}>
        <rect x={96} y={E.PANEL.h + 10} width={92} height={26} rx={4} className="ec-jack" />
        <circle cx={112} cy={E.PANEL.h + 23} r={6} className={`ec-ind ${s.word & E.BIT.foot ? 'on tx' : ''}`} />
        <text x={150} y={E.PANEL.h + 27} className="ec-small">
          PTT
        </text>
      </g>
      <g {...part({ k: 'paddle' }, `Paddle: ${cfg.paddle.mode}${cfg.paddle.swap ? ', swapped' : ''}`)}>
        <rect x={212} y={E.PANEL.h + 10} width={112} height={26} rx={4} className="ec-jack" />
        <circle cx={228} cy={E.PANEL.h + 23} r={6} className={`ec-ind ${s.word & E.BIT.dot ? 'on' : ''}`} />
        <text x={248} y={E.PANEL.h + 27} className="ec-small">
          DOT
        </text>
        <circle cx={276} cy={E.PANEL.h + 23} r={6} className={`ec-ind ${s.word & E.BIT.dash ? 'on' : ''}`} />
        <text x={300} y={E.PANEL.h + 27} className="ec-small">
          DASH
        </text>
      </g>
    </svg>
  );
}
