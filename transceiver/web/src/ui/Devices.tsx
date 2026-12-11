// The audio devices: where the receivers play and which microphone the transmitter takes. For a digital-mode program
// without TCI: the receivers to one end of a virtual audio cable, the microphone from the other's, CAT for the rest.

import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import * as D from '../engine/devices';
import * as H from '../engine/hostaudio';
import * as V from '../engine/vfos';

export function DevicesButton() {
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !wrap.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false);
    window.addEventListener('pointerdown', away);
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('pointerdown', away);
      window.removeEventListener('keydown', esc);
    };
  }, [open]);
  const dev = useStore((s) => s.devices);
  const hostChosen = H.useHost((s) => !!s.input || Object.keys(s.out).length > 0);
  const custom = !!(dev.input || dev.output) || hostChosen;
  return (
    <span className="devs" ref={wrap}>
      <button className={`btn ${custom ? 'on' : ''}`} aria-expanded={open} aria-haspopup="dialog" title="Audio devices: the speaker and the microphone (a virtual audio cable for digital-mode programs)" onClick={() => setOpen(!open)}>
        Devices…
      </button>
      {open && <Panel />}
    </span>
  );
}

/** The devices there are (kept current as they come and go), and asking for their names. */
function useDeviceList() {
  const [l, setL] = useState<{ inputs: D.Listed[]; outputs: D.Listed[]; named: boolean } | null>(null);
  const [err, setErr] = useState('');
  const refresh = () =>
    D.list()
      .then(setL)
      .catch((e: Error) => setErr(e.message));
  useEffect(() => {
    void refresh();
    navigator.mediaDevices.addEventListener?.('devicechange', refresh);
    return () => navigator.mediaDevices.removeEventListener?.('devicechange', refresh);
  }, []);
  // (names need the microphone allowed once: asking opens it and closes it again)
  const allow = async () => {
    try {
      const s = await navigator.mediaDevices.getUserMedia({ audio: true });
      for (const t of s.getTracks()) t.stop();
      await refresh();
    } catch (e) {
      setErr((e as Error).message);
    }
  };
  return { l, err, allow };
}

function put(p: Partial<D.Devices>) {
  const d = { ...useStore.getState().devices, ...p };
  D.save(d);
  useStore.setState({ devices: d });
}

/** The server computer's devices (read when shown, and again when a select is opened: they come and go). */
function useHostList() {
  const list = H.useHost((s) => s.list);
  const denied = H.useHost((s) => s.denied);
  useEffect(() => void H.refresh(), []);
  return { list, denied };
}

/** The server computer's devices of a kind, as a select's group (values "h:<id>"); one chosen that isn't there now
 * shown as such (it plays on, or takes from, the default meanwhile). */
function hostGroup(list: H.HostList | null, kind: 'inputs' | 'outputs', cur: string) {
  if (!list && !cur) return null;
  const devs = list?.[kind] ?? [];
  return (
    <optgroup label={`Server computer${list?.system ? ` (${list.system})` : ''}`}>
      {devs.map((d) => (
        <option key={d.id} value={`h:${d.id}`}>
          {d.name}
          {d.default ? ' (default)' : ''}
          {D.looksVirtual(d.name) ? ' (virtual)' : ''}
        </option>
      ))}
      {cur && !devs.some((d) => d.id === cur) && <option value={`h:${cur}`}>{list ? '(not there now: its default instead)' : '(server computer’s device)'}</option>}
    </optgroup>
  );
}

/** Where a receiver plays (`rx`: this browser's output, shared by the receivers it plays, or a server computer's
 * device of its own), or which microphone transmits (this browser's, or a server computer's): a select for a panel. */
export function DeviceSelect({ kind, label, rx }: { kind: 'output' | 'input'; label: string; rx?: number }) {
  const dev = useStore((s) => s.devices);
  const receivers = useStore((s) => s.receivers);
  const hostOut = H.useHost((s) => s.out);
  const hostIn = H.useHost((s) => s.input);
  const { l, err, allow } = useDeviceList();
  const { list: hl, denied } = useHostList();
  const ids = Object.keys(receivers).map(Number);
  const letter = rx !== undefined && ids.includes(rx) ? V.letter(ids, rx) : '';
  const browserList = kind === 'output' ? l?.outputs : l?.inputs;
  const outOk = kind === 'input' || D.canPickOutput();
  const host = kind === 'output' ? (letter ? H.outOf(letter, hostOut) : '') : hostIn;
  const value = host ? `h:${host}` : `b:${dev[kind]}`;
  const pick = (v: string) => {
    if (v === '\u0000names') return void allow();
    const id = v.slice(2);
    if (v.startsWith('h:')) {
      if (kind === 'output') H.setOut(letter, id);
      else H.setInput(id);
      return;
    }
    if (kind === 'output' && letter) H.setOut(letter, '');
    if (kind === 'input') H.setInput('');
    put({ [kind]: id });
  };
  const title =
    err ||
    (kind === 'output'
      ? `Where ${letter || 'the receivers'} play${letter ? 's' : ''}: this browser’s output (shared by the receivers it plays, with the transmit monitor and the CW sidetone), or a device of the server computer’s${outOk ? '' : ' (this browser plays on the system’s default only: Chrome and Edge can choose)'}`
      : 'The microphone the transmitter takes: this browser’s, or one of the server computer’s');
  return (
    <label className="txn devsel" title={denied ? `${title}. The server computer’s devices: ${denied}` : title}>
      <span className="st-l">{label}</span>
      <select value={value} aria-label={kind === 'output' ? `${letter || 'Receiver'} audio output` : 'Microphone input'} onFocus={() => void H.refresh()} onChange={(e) => pick(e.target.value)}>
        <optgroup label="This browser">
          <option value="b:">Default</option>
          {outOk &&
            browserList?.map((d) => (
              <option key={d.id} value={`b:${d.id}`}>
                {d.label}
                {D.looksVirtual(d.label) ? ' (virtual)' : ''}
              </option>
            ))}
          {dev[kind] && !browserList?.some((d) => d.id === dev[kind]) && <option value={`b:${dev[kind]}`}>(not connected: the default instead)</option>}
          {l && !l.named && <option value={'\u0000names'}>Show the devices’ names…</option>}
        </optgroup>
        {(kind === 'input' || letter) && hostGroup(hl, kind === 'output' ? 'outputs' : 'inputs', host)}
      </select>
    </label>
  );
}

function Panel() {
  // (it opens from its button's left edge; near the window's right it's moved left to stay in it, 8 px clear)
  const pop = useRef<HTMLDivElement>(null);
  const [dx, setDx] = useState(0);
  useLayoutEffect(() => {
    const fit = () => {
      const el = pop.current;
      if (!el || getComputedStyle(el).position === 'fixed') return setDx(0);
      const r = el.getBoundingClientRect();
      const natural = r.left - dx;
      const want = Math.max(8, Math.min(natural, window.innerWidth - 8 - r.width));
      const d = Math.round(want - natural);
      if (d !== dx) setDx(d);
    };
    fit();
    window.addEventListener('resize', fit);
    return () => window.removeEventListener('resize', fit);
  }, [dx]);
  const { l, err, allow } = useDeviceList();
  const { list: hl, denied } = useHostList();
  const dev = useStore((s) => s.devices);
  const receivers = useStore((s) => s.receivers);
  const ids = Object.keys(receivers).map(Number);
  const hostOut = H.useHost((s) => s.out);
  const hostIn = H.useHost((s) => s.input);
  const outOk = D.canPickOutput();
  const opt = (d: D.Listed) => (
    <option key={d.id} value={d.id}>
      {d.label}
      {D.looksVirtual(d.label) ? ' (virtual)' : ''}
    </option>
  );
  return (
    <div className="devs-pop" role="dialog" aria-label="Audio devices" ref={pop} style={dx ? { left: dx } : undefined}>
      <label className="devs-row">
        <span className="st-l">This browser plays on</span>
        <select value={dev.output} disabled={!outOk} onChange={(e) => put({ output: e.target.value })} aria-label="This browser's audio output">
          <option value="">Default</option>
          {l?.outputs.map(opt)}
          {dev.output && !l?.outputs.some((d) => d.id === dev.output) && <option value={dev.output}>(not connected: the default instead)</option>}
        </select>
      </label>
      {!outOk && <p className="devs-note">This browser plays on the system’s default only (Chrome and Edge can choose).</p>}
      {ids.map((id) => {
        const letter = V.letter(ids, id);
        const cur = H.outOf(letter, hostOut);
        return (
          <label className="devs-row" key={id}>
            <span className="st-l">Receiver {letter} plays on</span>
            <select value={cur ? `h:${cur}` : ''} onFocus={() => void H.refresh()} onChange={(e) => H.setOut(letter, e.target.value.slice(2))} aria-label={`Receiver ${letter} audio output`}>
              <option value="">This browser</option>
              {hostGroup(hl, 'outputs', cur)}
            </select>
          </label>
        );
      })}
      <label className="devs-row">
        <span className="st-l">Microphone</span>
        <select
          value={hostIn ? `h:${hostIn}` : `b:${dev.input}`}
          onFocus={() => void H.refresh()}
          onChange={(e) => {
            const v = e.target.value;
            if (v.startsWith('h:')) return H.setInput(v.slice(2));
            H.setInput('');
            put({ input: v.slice(2) });
          }}
          aria-label="Microphone input"
        >
          <optgroup label="This browser">
            <option value="b:">Default</option>
            {l?.inputs.map((d) => (
              <option key={d.id} value={`b:${d.id}`}>
                {d.label}
                {D.looksVirtual(d.label) ? ' (virtual)' : ''}
              </option>
            ))}
            {dev.input && !l?.inputs.some((d) => d.id === dev.input) && <option value={`b:${dev.input}`}>(not connected: the default instead)</option>}
          </optgroup>
          {hostGroup(hl, 'inputs', hostIn)}
        </select>
      </label>
      {denied && <p className="devs-note">The server computer’s devices: {denied}</p>}
      {hl?.error && <p className="devs-note warn-text">The server computer’s devices: {hl.error}</p>}
      {l && !l.named && (
        <button className="btn" onClick={() => void allow()}>
          Show the devices’ names
        </button>
      )}
      {err && <p className="devs-note warn-text">{err}</p>}
      <p className="devs-note">
        A receiver played on the server computer’s device is heard there, at its level and pan here, and not here; the microphone can be one of its devices too (no browser permission needed: VOX, the meter and the monitor work as with this browser’s). For a digital-mode program: the receivers to a virtual audio cable (BlackHole, VB-CABLE), the microphone from the cable the program plays into, and CAT (rigctld, localhost:4532). Programs that speak TCI (localhost:40001) need neither: their audio goes over TCI.
      </p>
    </div>
  );
}
