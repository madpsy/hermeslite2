// The RC-28's and the TM-2's parts of the Controllers window: a live drawing of each (buttons down, LEDs lit, the
// TM-2's display as it's sent), its settings (what each control does, from the catalogue; LEDs; the TM-2's backlight
// colours and its knobs' pages), how to connect it, and the TM-2's Display test. Neither has been tried on a real unit
// here: they are built from their protocols (FlexRC-28's capture; Tmate2_C's code) and checked against those.

import { useState, useSyncExternalStore } from 'react';
import { useStore } from '../store';
import * as R from '../engine/rc28';
import * as F from '../engine/tm2';
import * as D from '../engine/tm2display';
import * as Cat from '../engine/catalogue';
import { LED_WHATS } from '../engine/ecoder';
import * as ctl from './ctlctl';
import * as rc28ctl from './rc28ctl';
import * as tm2ctl from './tm2ctl';
import { BindingEditor } from './TargetPicker';

function Head({ name, kind, here, add, help }: { name: string; kind: string; here: string | null; add: () => Promise<string | null>; help: string }) {
  const server = useStore((s) => s.ctlServer);
  const [err, setErr] = useState('');
  const onServer = server?.devices.filter((d) => d.kind === kind) ?? [];
  return (
    <>
      <div className="spots-row">
        <b>{name}</b>
        <span className="dim">{here ? `in this browser: ${here}` : onServer.length ? `on the server computer: ${onServer.map((d) => d.name + (d.applying ? ' (applied here)' : '')).join(', ')}` : 'none connected'}</span>
        <button className="btn" disabled={!ctl.hidSupported()} title={`An ${name} plugged into this computer (the browser asks which)`} onClick={() => void add().then((e) => setErr(e ?? ''))}>
          Add an {name.replace(/^(Icom|ELAD) /, '')}…
        </button>
        {err && <span className="spots-state closed">{err}</span>}
      </div>
      <p className="dim ecs-help">{help}</p>
    </>
  );
}

const ledChoice = (v: string, set: (v: R.Settings['f1Led']) => void, label: string) => (
  <select value={v} aria-label={label} onChange={(e) => set(e.target.value as R.Settings['f1Led'])}>
    <option value="fn">What the button does (on, chosen)</option>
    {LED_WHATS.filter((w) => w.v !== 'shift' && !w.v.startsWith('second')).map((w) => (
      <option key={w.v} value={w.v}>
        {w.label}
      </option>
    ))}
  </select>
);

// ---------------------------------------------------------------------------------------------------------------
// RC-28

export function Rc28Section() {
  const cfg = useStore((s) => s.rc28);
  const v = useSyncExternalStore(rc28ctl.subscribe, rc28ctl.getView, rc28ctl.getView);
  const put = (p: Partial<R.Settings>) => rc28ctl.setSettings(R.clean({ ...cfg, ...p }));
  const down = (b: R.Button) => (v.buttons & (1 << R.BUTTON_BIT[b])) === 0;
  const lit = (bit: number) => (v.leds & (1 << bit)) === 0;
  return (
    <section className="ecs" aria-label="Icom RC-28">
      <Head
        name="Icom RC-28"
        kind="rc28"
        here={v.here}
        add={ctl.addRc28}
        help="A tuning dial with TX, F1 and F2. Plug it into this computer (Chrome or Edge) or into the server computer (on Linux the installer's udev rule lets the server open it). Built from its USB protocol, not yet tried on a real RC-28 here. TX is PTT through the same paths and guards as the page's own; on the server computer, the server keys it."
      />
      <div className="ecs-main">
        <svg className="hidpanel" viewBox="0 0 300 170" role="img" aria-label={`RC-28: TX ${down('ptt') ? 'down' : 'up'}, F1 ${down('f1') ? 'down' : 'up'}, F2 ${down('f2') ? 'down' : 'up'}`}>
          <rect x={4} y={4} width={292} height={162} rx={10} className="ec-body" />
          <circle cx={150} cy={78} r={56} className="ec-dial" />
          <circle cx={150} cy={78} r={10} className="ec-hub" />
          {([['ptt', 'TX', 60, 0, 'tx'], ['f1', 'F1', 150, 1, ''], ['f2', 'F2', 240, 2, '']] as const).map(([b, name, x, bit, cls]) => (
            <g key={b} className={`ec-part ${down(b) ? 'down' : ''}`}>
              <rect x={x - 22} y={140} width={44} height={18} rx={3} className="ec-key" />
              <text x={x} y={153} className="ec-keytext">
                {name}
              </text>
              <circle cx={x} cy={130} r={4} className={`ec-ind ${lit(bit) ? `on ${cls}` : ''}`} />
            </g>
          ))}
          <circle cx={272} cy={22} r={4} className={`ec-ind ${lit(3) ? 'on' : ''}`} />
          <text x={258} y={25} className="ec-small" style={{ textAnchor: 'end' }}>
            Link
          </text>
        </svg>
        <div className="ecs-edit">
          <h3>Dial</h3>
          <div className="ecs-row">
            <BindingEditor kind="knob" label="RC-28 dial" value={cfg.dial} onChange={(t) => t && put({ dial: t })} />
            <label>
              <input type="checkbox" checked={cfg.invert} onChange={(e) => put({ invert: e.target.checked })} /> the other way
            </label>
          </div>
          <h3>TX</h3>
          <div className="seg" role="group" aria-label="TX button">
            <button className={cfg.ptt === 'hold' ? 'on' : ''} onClick={() => put({ ptt: 'hold' })}>
              PTT while held
            </button>
            <button className={cfg.ptt === 'toggle' ? 'on' : ''} title="Not for CW: in CW it keys only while held" onClick={() => put({ ptt: 'toggle' })}>
              On/off a press
            </button>
          </div>
          {(['f1', 'f2'] as const).map((b) => (
            <div key={b}>
              <h3>{b.toUpperCase()}</h3>
              <div className="ecs-row">
                Tap <BindingEditor kind="button" label={`${b} tap`} value={cfg[b]} none="Nothing" onChange={(t) => put({ [b]: t } as Partial<R.Settings>)} />
              </div>
              <div className="ecs-row">
                Held (600 ms) <BindingEditor kind="button" label={`${b} held`} value={cfg[`${b}Hold`]} none="Nothing" onChange={(t) => put({ [`${b}Hold`]: t } as Partial<R.Settings>)} />
              </div>
              <div className="ecs-row">LED {ledChoice(cfg[`${b}Led`], (x) => put({ [`${b}Led`]: x } as Partial<R.Settings>), `${b} LED`)}</div>
            </div>
          ))}
          <h3>Link LED</h3>
          <div className="ecs-row">
            <select value={cfg.link} aria-label="Link LED" onChange={(e) => put({ link: e.target.value as R.Link })}>
              <option value="blinkdown">Lit while connected to a radio, blinking while not</option>
              <option value="connected">Lit while connected to a radio</option>
              <option value="on">Always lit</option>
              <option value="off">Off</option>
            </select>
            <label>
              <input type="checkbox" checked={cfg.holdFlash} onChange={(e) => put({ holdFlash: e.target.checked })} /> a held button's LED flips
            </label>
          </div>
        </div>
      </div>
    </section>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// TM-2

const PAGE_NAMES: Record<string, string> = Object.fromEntries([...D.E1_PAGES, ...D.E2_PAGES].map((p) => [p.id, Cat.fnLabel(p.fn)]));

function Lcd({ f }: { f: F.Frame }) {
  const g = (n: string) => F.getField(f, n) === 1;
  const bars = F.BAR_FIELDS.filter((b) => g(b)).length;
  const rgb = `rgb(${F.getField(f, 'rgb_red')}, ${F.getField(f, 'rgb_green')}, ${F.getField(f, 'rgb_blue')})`;
  const modes = Object.entries(D.MODE_FIELDS)
    .filter(([, fs]) => fs.every(g))
    .map(([m]) => m)
    .pop();
  const on = (n: string, t: string) => (g(n) ? t : '');
  return (
    <g>
      <rect x={20} y={14} width={260} height={92} rx={4} style={{ fill: rgb, opacity: 0.9 }} />
      <text x={28} y={32} className="tm2-lcd">
        {[on('rx', 'RX'), on('tx', 'TX'), on('err', 'ERR'), modes ?? '', on('nr2', 'NR'), on('nb2', 'NB'), on('an2', 'AN'), on('rit', 'RIT'), on('xit', 'XIT')].filter(Boolean).join(' ')}
      </text>
      {Array.from({ length: 15 }, (_, i) => (
        <rect key={i} x={28 + i * 9} y={38} width={7} height={10} className={`tm2-bar ${i < bars ? 'on' : ''}`} />
      ))}
      <text x={272} y={48} className="tm2-lcd" style={{ textAnchor: 'end' }}>
        {F.readSmeter(f).trim()}
        {g('dbm') ? ' dBm' : g('w') ? ' W' : ''}
      </text>
      <text x={272} y={80} className="tm2-main">
        {F.readMain(f)}
        {g('hz') ? ' Hz' : ''}
      </text>
      <text x={28} y={80} className="tm2-lcd">
        {g('vfo') ? `VFO ${g('a') ? 'A' : g('b') ? 'B' : ''}` : ''}
      </text>
      <text x={28} y={100} className="tm2-lcd">
        {[...D.E1_PAGES, ...D.E2_PAGES].filter((p) => p.seg && g(p.seg)).map((p) => p.label).join(' ')}
      </text>
    </g>
  );
}

export function Tm2Section() {
  const cfg = useStore((s) => s.tm2);
  const v = useSyncExternalStore(tm2ctl.subscribe, tm2ctl.getView, tm2ctl.getView);
  const put = (p: Partial<D.Settings>) => tm2ctl.setSettings(D.clean({ ...cfg, ...p }));
  const down = (b: F.Button) => F.isDown(v.buttons, b);
  const led = (n: string) => F.getField(v.frame, n) === 1;
  const colour = (k: 'rx' | 'tx' | 'warn' | 'tune', label: string) => (
    <label>
      {label}{' '}
      <select value={cfg[k]} onChange={(e) => put({ [k]: e.target.value } as Partial<D.Settings>)}>
        {D.COLOUR_NAMES.map((c) => (
          <option key={c} value={c}>
            {c}
          </option>
        ))}
      </select>
    </label>
  );
  const pages = (k: 'e1' | 'e2') => (
    <span className="mapedit-list" role="group" aria-label={`${k.toUpperCase()} pages`}>
      {(k === 'e1' ? D.E1_PAGES : D.E2_PAGES).map((p) => (
        <label key={p.id} title={PAGE_NAMES[p.id]}>
          <input
            type="checkbox"
            checked={cfg[k].includes(p.id)}
            onChange={(e) => {
              const all = (k === 'e1' ? D.E1_PAGES : D.E2_PAGES).map((x) => x.id);
              const next = e.target.checked ? all.filter((x) => cfg[k].includes(x) || x === p.id) : cfg[k].filter((x) => x !== p.id);
              if (next.length) put({ [k]: next } as Partial<D.Settings>);
            }}
          />
          {p.label}
        </label>
      ))}
    </span>
  );
  return (
    <section className="ecs" aria-label="ELAD TM-2">
      <Head
        name="ELAD TM-2"
        kind="tm2"
        here={v.here}
        add={ctl.addTm2}
        help="A tuning console with a display: the main knob, E1 and E2 (a tap steps their page, a hold does its own), F1–F6. Plug it into this computer (Chrome or Edge) or into the server computer (the installer's udev rule on Linux). Built from Tmate2_C's protocol and checked against its own frames, not yet tried on a real TM-2 here. The transmit segments (TX, DRV, W, MW, XIT) are only ELAD's names: nobody here has seen them lit, so the Display test shows what each draws."
      />
      <div className="ecs-main">
        <div>
          <svg className="hidpanel" viewBox="0 0 300 240" role="img" aria-label="TM-2">
            <rect x={4} y={4} width={292} height={232} rx={10} className="ec-body" />
            <Lcd f={v.frame} />
            <circle cx={150} cy={170} r={44} className={`ec-dial ${down('main') ? 'down' : ''}`} />
            {(['e1', 'e2'] as const).map((k, i) => (
              <g key={k} className={`ec-part ${down(k) ? 'down' : ''}`}>
                <circle cx={i ? 255 : 45} cy={150} r={16} className="ec-knob" />
                <text x={i ? 255 : 45} y={180} className="ec-small">
                  {k.toUpperCase()}
                </text>
              </g>
            ))}
            {(['f1', 'f2', 'f3', 'f4', 'f5', 'f6'] as const).map((k, i) => (
              <g key={k} className={`ec-part ${down(k) ? 'down' : ''}`}>
                <rect x={(i < 3 ? 22 : 214) + (i % 3) * 22} y={196} width={18} height={14} rx={2} className="ec-key" />
                <text x={(i < 3 ? 31 : 223) + (i % 3) * 22} y={206} className="ec-keytext">
                  {i + 1}
                </text>
              </g>
            ))}
            <circle cx={30} cy={226} r={4} className={`ec-ind ${led('usb_led') ? 'on' : ''}`} />
            <circle cx={270} cy={226} r={4} className={`ec-ind ${led('lock_led') ? 'on tx' : ''}`} />
            <text x={262} y={229} className="ec-small" style={{ textAnchor: 'end' }}>
              TUNE LOCK
            </text>
          </svg>
          <div className="spots-row">
            <button className={`btn ${v.test !== null ? 'on' : ''}`} disabled={!v.here && !(useStore.getState().ctlServer?.devices.some((d) => d.kind === 'tm2' && d.applying) ?? false)} title="Each group of the display's segments in turn, the LEDs, the backlight's colours" onClick={() => tm2ctl.displayTest(v.test === null)}>
              {v.test === null ? 'Display test' : 'Stop the test'}
            </button>
            {v.test !== null && <span className="dim">{D.TEST_GROUPS[v.test]?.name}</span>}
          </div>
        </div>
        <div className="ecs-edit">
          <h3>Main knob</h3>
          <div className="ecs-row">
            <BindingEditor kind="knob" label="TM-2 main knob" value={cfg.dial} onChange={(t) => t && put({ dial: t })} />
            <label>
              <input type="checkbox" checked={cfg.invert} onChange={(e) => put({ invert: e.target.checked })} /> the other way
            </label>
            <label>
              Acceleration{' '}
              <select value={cfg.accel} onChange={(e) => put({ accel: e.target.value as D.Settings['accel'] })}>
                <option value="off">off</option>
                <option value="mild">mild</option>
                <option value="strong">strong</option>
              </select>
            </label>
          </div>
          <div className="ecs-row">
            Push <BindingEditor kind="button" label="Main push" value={cfg.main} none="Nothing" onChange={(t) => put({ main: t })} />
          </div>
          <div className="ecs-row">
            Held <BindingEditor kind="button" label="Main held" value={cfg.mainHold} none="Nothing" onChange={(t) => put({ mainHold: t })} />
          </div>
          <h3>E1 and E2: their pages (a tap steps them)</h3>
          <div className="ecs-row">E1 {pages('e1')}</div>
          <div className="ecs-row">
            E1 held <BindingEditor kind="button" label="E1 held" value={cfg.e1Hold} none="Nothing" onChange={(t) => put({ e1Hold: t })} />
          </div>
          <div className="ecs-row">E2 {pages('e2')}</div>
          <div className="ecs-row">
            E2 held <BindingEditor kind="button" label="E2 held" value={cfg.e2Hold} none="Nothing" onChange={(t) => put({ e2Hold: t })} />
          </div>
          <h3>F1–F6</h3>
          {cfg.f.map((b, i) => (
            <div key={i} className="ecs-row">
              F{i + 1} <BindingEditor kind="button" label={`F${i + 1}`} value={b} none="Nothing" onChange={(t) => put({ f: cfg.f.map((x, j) => (j === i ? t : x)) })} />
              held <BindingEditor kind="button" label={`F${i + 1} held`} value={cfg.fHold[i] ?? null} none="Nothing" onChange={(t) => put({ fHold: cfg.fHold.map((x, j) => (j === i ? t : x)) })} />
            </div>
          ))}
          <h3>Display</h3>
          <div className="ecs-row">
            {colour('rx', 'Receiving')}
            {colour('tx', 'Transmitting')}
            {colour('warn', 'SWR or amplifier warning')}
            {colour('tune', 'Tuning')}
          </div>
          <div className="ecs-row">
            <label>
              Warn from SWR <input className="numin" type="number" min={1.2} max={10} step={0.1} value={cfg.swrWarn} onChange={(e) => put({ swrWarn: Number(e.target.value) })} />
            </label>
            <label>
              Beside the S-meter{' '}
              <select value={cfg.readout} onChange={(e) => put({ readout: e.target.value as D.Readout })}>
                <option value="dbm">the level (dBm)</option>
                <option value="snr">the SNR (dB)</option>
                <option value="off">nothing</option>
              </select>
            </label>
            <label>
              Contrast <input className="numin" type="number" min={0} max={255} value={cfg.contrast} onChange={(e) => put({ contrast: Number(e.target.value) })} />
            </label>
            <label>
              <input type="checkbox" checked={cfg.dimWhenDown} onChange={(e) => put({ dimWhenDown: e.target.checked })} /> dim while not connected
            </label>
            <label>
              <input type="checkbox" checked={cfg.clickOnHold} onChange={(e) => put({ clickOnHold: e.target.checked })} /> click when a press becomes a hold
            </label>
          </div>
        </div>
      </div>
    </section>
  );
}
