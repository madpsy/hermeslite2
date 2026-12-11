// The audio devices: where the receivers play and which microphone the transmitter takes. For a digital-mode program
// without TCI: the receivers to one end of a virtual audio cable, the microphone from the other's, CAT for the rest.

import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import * as D from '../engine/devices';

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
  const custom = !!(dev.input || dev.output);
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

/** Where the receivers (and the monitor and sidetone) play, or which microphone transmits: a select for a panel. */
export function DeviceSelect({ kind, label }: { kind: 'output' | 'input'; label: string }) {
  const dev = useStore((s) => s.devices);
  const { l, err, allow } = useDeviceList();
  const list = kind === 'output' ? l?.outputs : l?.inputs;
  const off = kind === 'output' && !D.canPickOutput();
  const cur = dev[kind];
  return (
    <label className="txn devsel" title={off ? 'This browser plays on the system’s default only (Chrome and Edge can choose)' : err || (kind === 'output' ? 'Where the receivers, the transmit monitor and the CW sidetone play' : 'The microphone the transmitter takes')}>
      <span className="st-l">{label}</span>
      <select
        value={cur}
        disabled={off}
        aria-label={kind === 'output' ? 'Audio output' : 'Microphone input'}
        onChange={(e) => (e.target.value === '\u0000names' ? void allow() : put({ [kind]: e.target.value }))}
      >
        <option value="">Default</option>
        {list?.map((d) => (
          <option key={d.id} value={d.id}>
            {d.label}
            {D.looksVirtual(d.label) ? ' (virtual)' : ''}
          </option>
        ))}
        {cur && !list?.some((d) => d.id === cur) && <option value={cur}>(not connected)</option>}
        {l && !l.named && <option value={'\u0000names'}>Show the devices’ names…</option>}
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
  const dev = useStore((s) => s.devices);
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
        <span className="st-l">Receivers play on</span>
        <select value={dev.output} disabled={!outOk} onChange={(e) => put({ output: e.target.value })} aria-label="Receiver audio output">
          <option value="">Default</option>
          {l?.outputs.map(opt)}
        </select>
      </label>
      {!outOk && <p className="devs-note">This browser plays on the system’s default only (Chrome and Edge can choose).</p>}
      <label className="devs-row">
        <span className="st-l">Microphone</span>
        <select value={dev.input} onChange={(e) => put({ input: e.target.value })} aria-label="Microphone input">
          <option value="">Default</option>
          {l?.inputs.map(opt)}
        </select>
      </label>
      {l && !l.named && (
        <button className="btn" onClick={() => void allow()}>
          Show the devices’ names
        </button>
      )}
      {err && <p className="devs-note warn-text">{err}</p>}
      <p className="devs-note">
        For a digital-mode program: the receivers to a virtual audio cable (BlackHole, VB-CABLE), the microphone from the cable the program plays into, and CAT (rigctld, localhost:4532). Programs that speak TCI (localhost:40001) need neither: their audio goes over TCI.
      </p>
    </div>
  );
}
