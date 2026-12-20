// KiwiSDR (Offload) receivers: a receiver on a KiwiSDR running the kiwi-offload firmware (not the stock KiwiSDR
// software). The server takes raw I/Q slices from the box's kbridge and runs them through its own receiver chain,
// so every receiver control works as on the radio's; or the box demodulates (the server a listener on its web
// server, kweb, its audio processed here as an UberSDR receiver's is), sharing it with its web listeners. The window
// (a dock panel; a dialog without a dock) finds boxes on the server's network, checks one by its address, saves it
// for everyone on this server (with its calibration), and starts a receiver there, demodulated as chosen for that
// box (remembered); its lists are the new receiver window's KiwiSDR (Offload) choice too (AddRx.tsx); the receiver's
// badge says how it's doing, switches who demodulates it, and brings it back when it has stopped.

import { useEffect, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as D from '../engine/dock';
import * as K from '../engine/kiwi';
import * as windows from '../engine/windows';
import { KiwiRxState_Phase as Phase, type KiwiBox, type KiwiFound, type KiwiInfo, type KiwiProbed, type ReceiverParams, type ReceiverState } from '../wire/gen/control_pb';
import { edit as dockEdit, InPanel, useDock } from './Dock';
import { SourceMark } from './SourceLogo';
import * as kiwictl from './kiwictl';

/** Open the window: its panel in the dock (its window brought forward if it has one), or the dialog without one. */
export function openKiwi(): void {
  if (useDock.getState().docked) {
    if (!windows.focus('p-kiwi')) dockEdit((l) => D.show(l, 'kiwi', true));
  } else useStore.getState().set({ kiwiOpen: true });
}

/** The link to kiwi-offload (a new tab). */
export function FirmwareLink() {
  return (
    <a className="kw-link" href={K.FIRMWARE_URL} target="_blank" rel="noopener noreferrer" title={`${K.FIRMWARE_URL} (a new tab)`}>
      kiwi-offload ↗
    </a>
  );
}

/** What a box must run. `short`: the one line (the source choice, an empty search, a refused check). */
export function FirmwareNote({ short = false }: { short?: boolean }) {
  if (short)
    return (
      <p className="dim kw-fw">
        A KiwiSDR running the kiwi-offload firmware, not the stock KiwiSDR software. <FirmwareLink />
      </p>
    );
  return (
    <div className="kw-note" role="note">
      <p>
        <b>Needs a KiwiSDR running the kiwi-offload firmware, not the stock KiwiSDR software.</b> <FirmwareLink />
      </p>
      <p className="dim">
        kiwi-offload replaces the KiwiSDR’s software; it’s installed from that page; <code>sudo systemctl enable --now kiwid</code> turns the board back into a stock KiwiSDR.
      </p>
      <p className="dim">kbridge has no password: keep the box on your own network.</p>
    </div>
  );
}

/** Who demodulates, each way: its words in full, in short, and why. */
const WHO: [K.Who, string, string, string][] = [
  [
    'server',
    'this server (raw I/Q: every control)',
    'this server',
    'Raw I/Q from the box’s kbridge, demodulated here: every receiver control works (noise blanker, notches, ANF, the adaptive filter, binaural, AGC). kbridge serves one host at a time.',
  ],
  [
    'box',
    'the KiwiSDR (shares it with its web listeners; fewer controls)',
    'the KiwiSDR',
    'The box demodulates: this server joins its web server (kweb) as an ordinary listener with one VFO and processes its audio after the box’s demodulator (noise reduction, EQ, the squelch, decoders and the mixer as usual). It shares the box with its other web listeners, needs no kbridge (which serves one host at a time) and uses less of the box’s link; only what kweb’s demodulator offers (its modes, ±12 kHz, its AGC and noise blanker).',
  ],
];

/** "Demodulated by": this server or the KiwiSDR. `short`: the words in short (a list's row, the badge). */
export function DemodChoice({ value, onChange, disabled = false, short = false }: { value: K.Who; onChange: (w: K.Who) => void; disabled?: boolean; short?: boolean }) {
  return (
    <span className={`kw-demod ${short ? 'short' : ''}`}>
      <span className="st-l">Demodulated by</span>
      <span className="seg" role="radiogroup" aria-label="Demodulated by">
        {WHO.map(([w, long, sh, why]) => (
          <button key={w} role="radio" aria-checked={w === value} className={w === value ? 'on' : ''} disabled={disabled} title={why} onClick={() => w !== value && onChange(w)}>
            {short ? sh : long}
          </button>
        ))}
      </span>
    </span>
  );
}

/** A box's choice, remembered for it (saved boxes by id, others by address). */
function BoxDemod({ box, full, short = true }: { box: { boxId: number; label: string; address: string }; full: boolean; short?: boolean }) {
  const who = useStore((s) => K.choiceFor(s.kiwiDemod, box));
  return <DemodChoice value={who} short={short} disabled={!full} onChange={(w) => kiwictl.choose(box, w)} />;
}

/** The window: in the dock (a panel), and over the page when asked for without one, or from the radio list. */
export function KiwiHost() {
  const docked = useDock((s) => s.docked);
  const open = useStore((s) => s.kiwiOpen);
  const set = useStore((s) => s.set);
  useEffect(() => {
    if (!open) return;
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ kiwiOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [open, set]);
  return (
    <>
      {docked && (
        <InPanel id="kiwi">
          <KiwiPanel />
        </InPanel>
      )}
      {open && (
        <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ kiwiOpen: false })}>
          <section className="picker ub kw" role="dialog" aria-label="KiwiSDR (Offload)">
            <header>
              <h2>
                <SourceMark kind="kiwi" size={16} /> KiwiSDR (Offload)
              </h2>
              <button className="btn" aria-label="Close" onClick={() => set({ kiwiOpen: false })}>
                ✕
              </button>
            </header>
            <KiwiPanel />
          </section>
        </div>
      )}
    </>
  );
}

export function KiwiPanel() {
  return (
    <div className="ub-body kw-body">
      <FirmwareNote />
      <p className="dim kw-intro">
        This server takes raw I/Q from the box and runs its own receiver on it, so every control works as on your radio’s (noise blanker, notches, ANF, the adaptive filter, binaural, AGC). Or
        the KiwiSDR demodulates: this server listens on its web page as anyone does, sharing the box with its web listeners (no kbridge, which serves one host at a time) and using less of its
        link, with only what its demodulator offers. Chosen for each box as you listen. No radio is needed to listen; you transmit on your radio as usual.
      </p>
      <KiwiBrowse />
    </div>
  );
}

/** The boxes to listen on (found on this network, saved, by address), each demodulated as chosen for it: the
 * window's, and the new receiver window's KiwiSDR (Offload) choice. */
export function KiwiBrowse() {
  const full = useStore((s) => s.access) === 'full';
  const found = useStore((s) => s.kiwiFound);
  const boxes = useStore((s) => s.kiwiBoxes);
  // (looked for each time it opens: what's on the network changes)
  useEffect(() => kiwictl.browse(), []);
  return (
    <>
      {!full && <p className="warn-text">Sign in to listen on a KiwiSDR (Offload) or to save one.</p>}
      <section className="kw-sec" aria-label="Found on this network">
        <h3>Found on this network</h3>
        <FoundList found={found} boxes={boxes} full={full} onRefresh={() => kiwictl.browse(true)} />
      </section>
      <section className="kw-sec" aria-label="Saved">
        <h3>Saved{boxes.length ? ` (${boxes.length})` : ''}</h3>
        <SavedList boxes={boxes} full={full} />
      </section>
      <section className="kw-sec" aria-label="Add by address">
        <h3>Add by address</h3>
        <ByAddress full={full} boxes={boxes} />
      </section>
    </>
  );
}

/** "in use by …" when another host has the box. */
function UseChip({ info }: { info: KiwiInfo | undefined }) {
  const u = K.useOf(info);
  if (u.use === 'unknown') return null;
  return <span className={`ub-chip ${u.use === 'other' ? 'warn' : ''}`}>{u.text}</span>;
}

async function saveFound(host: string, port: number, webPort: number, mdns: string) {
  const label = K.addressText(host, port);
  try {
    const r = await kiwictl.save({ label, host, port, webPort: webPort || K.KWEB_PORT, origin: 'local', originKey: mdns });
    notify(`${label} saved${r.note ? `: ${r.note}` : ''}`);
  } catch (e) {
    notify(`${label} can’t be saved: ${(e as Error).message}`);
  }
}

/** The boxes found on the server's network: what each is, and Listen / Save. */
export function FoundList({ found, boxes, full, onRefresh }: { found: KiwiFound | null; boxes: KiwiBox[]; full: boolean; onRefresh: () => void }) {
  const list = found?.local ?? [];
  const searching = !found || !found.done;
  return (
    <>
      <div className="ub-bar">
        <span className="dim" role="status">
          {searching ? 'Searching this server’s network…' : `${list.length} found`}
          {found?.note && ` · ${found.note}`}
        </span>
        <button className="btn" disabled={searching} onClick={onRefresh}>
          Refresh
        </button>
      </div>
      {!searching && !list.length && (
        <div className="ub-empty kw-empty">
          <p>No KiwiSDR (Offload) found on this network.</p>
          <FirmwareNote short />
        </div>
      )}
      {list.length > 0 && (
        <table className="ub-table">
          <tbody>
            {list.map((l) => {
              const address = K.addressText(l.host, l.port);
              const s = K.savedAs(boxes, l.host, l.port, l.mdns);
              const i = l.info;
              return (
                <tr key={address}>
                  <td>
                    <SourceMark kind="kiwi" size={12} /> <b>{address}</b>
                    {l.mdns && <span className="dim"> {l.mdns}</span>}
                    <div className="dim ub-url">
                      {K.modelText(i)}
                      {i?.kbridge && ` · kbridge ${i.kbridge}`}
                      {i?.hostDdcs ? ` · ${K.ddcsFree(i)} of ${i.hostDdcs} DDCs free` : ''}
                      {i && ` · ${K.gpsText(i)}`}
                      {i?.hostAttached && <UseChip info={i} />}
                      {s && <span className="ub-chip">saved as {s.label}</span>}
                    </div>
                    <BoxDemod box={s ? { boxId: s.id, label: s.label, address } : { boxId: 0, label: address, address }} full={full} />
                  </td>
                  <td className="ub-acts">
                    <button className="btn primary" disabled={!full} onClick={() => kiwictl.listen(s ? { boxId: s.id, label: s.label, address } : { boxId: 0, label: address, address })}>
                      Listen
                    </button>
                    {!s && (
                      <button className="btn" disabled={!full} onClick={() => void saveFound(l.host, l.port, l.webPort, l.mdns)}>
                        Save
                      </button>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </>
  );
}

/** The saved boxes: how each is now, its own page, Listen, and its settings. */
export function SavedList({ boxes, full }: { boxes: KiwiBox[]; full: boolean }) {
  const [edit, setEdit] = useState<number | null>(null);
  if (!boxes.length) return <p className="dim ub-empty">None saved yet. Save one found on this network or added by its address; saved boxes are shared with everyone on this server.</p>;
  return (
    <table className="ub-table">
      <tbody>
        {boxes.map((b) => {
          const i = b.info;
          const address = K.addressText(b.host, b.port);
          const overload = !!i && i.adcOverloadPerS > 0;
          return (
            <tr key={b.id}>
              <td>
                <SourceMark kind="kiwi" size={12} /> <b>{b.label || address}</b>
                <a className="kw-link kw-page" href={K.kwebUrl(b.host, b.webPort)} target="_blank" rel="noopener noreferrer" title="The box’s own page (a new tab)">
                  its page ↗
                </a>
                <div className="dim ub-url">
                  {address}
                  {i && ` · ${K.modelText(i)}`}
                  {i?.hostDdcs ? ` · ${K.ddcsFree(i)} of ${i.hostDdcs} DDCs free` : ''}
                  {i && ` · ${K.gpsText(i)}`}
                  <UseChip info={i} />
                  {overload && (
                    <span className="ub-chip warn" title={`The ADC overloaded ${i!.adcOverloadPerS.toFixed(1)} times a second`}>
                      overload
                    </span>
                  )}
                  {b.calDb !== 0 && <span className="ub-chip">cal {b.calDb > 0 ? '+' : ''}{b.calDb} dB</span>}
                </div>
                <BoxDemod box={{ boxId: b.id, label: b.label || address, address }} full={full} />
                {edit === b.id && <EditBox box={b} onDone={() => setEdit(null)} />}
              </td>
              <td className="ub-acts">
                <button className="btn primary" disabled={!full} onClick={() => kiwictl.listen({ boxId: b.id, label: b.label || address, address })}>
                  Listen
                </button>
                <button className="btn" disabled={!full} aria-expanded={edit === b.id} onClick={() => setEdit(edit === b.id ? null : b.id)}>
                  Edit
                </button>
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

const dbIn = (s: string, lo: number, hi: number): number | null => {
  const v = Number(s.trim());
  return s.trim() !== '' && Number.isFinite(v) && v >= lo && v <= hi ? Math.round(v * 10) / 10 : null;
};

function EditBox({ box, onDone }: { box: KiwiBox; onDone: () => void }) {
  const [name, setName] = useState(box.label);
  const [cal, setCal] = useState(String(box.calDb));
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState('');
  const [deleting, setDeleting] = useState(false);
  const [typed, setTyped] = useState('');
  const label = box.label || K.addressText(box.host, box.port);
  const calV = dbIn(cal, -40, 40);
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    setErr('');
    try {
      await f();
      onDone();
    } catch (e) {
      setErr((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="ub-edit">
      <label className="rot-row">
        Name
        <input value={name} maxLength={60} onChange={(e) => setName(e.target.value)} />
      </label>
      <label className="rot-row" title="Added to its levels (dBm): this box’s own calibration, against a known signal">
        Calibration
        <input className="kw-num" type="number" step={0.1} min={-40} max={40} value={cal} onChange={(e) => setCal(e.target.value)} /> dB
      </label>
      <span className="dim">Its attenuator is set on the box’s own admin page.</span>
      <div className="rot-row">
        <button
          className="btn primary"
          disabled={busy || calV === null}
          onClick={() =>
            void run(async () => {
              const r = await kiwictl.save({ ...kiwictl.editOf(box), label: name.trim(), calDb: calV! });
              if (r.note) notify(r.note);
            })
          }
        >
          {busy ? 'Saving…' : 'Save'}
        </button>
        <button className="btn" disabled={busy} onClick={() => setDeleting(true)}>
          Remove…
        </button>
        <button className="btn" onClick={onDone}>
          Cancel
        </button>
      </div>
      {deleting && (
        <div className="kw-delete">
          <p>Remove {label} for everyone on this server? Receivers on it now stay until removed.</p>
          <div className="rot-row">
            <label className="rot-row">
              Type its name to remove it
              <input value={typed} placeholder={label} autoFocus spellCheck={false} autoComplete="off" onChange={(e) => setTyped(e.target.value)} />
            </label>
            <button className="btn danger" disabled={busy || typed.trim().toLowerCase() !== label.toLowerCase()} onClick={() => void run(() => kiwictl.remove(box.id))}>
              Remove it
            </button>
            <button className="btn" onClick={() => (setDeleting(false), setTyped(''))}>
              Keep it
            </button>
          </div>
        </div>
      )}
      {err && <p className="warn-text">{err}</p>}
    </div>
  );
}

function ByAddress({ full, boxes }: { full: boolean; boxes: KiwiBox[] }) {
  const [addr, setAddr] = useState('');
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [res, setRes] = useState<KiwiProbed | null>(null);
  const parsed = K.parseAddress(addr);
  const check = async () => {
    if (!parsed) return;
    setBusy(true);
    try {
      const r = await kiwictl.probe(addr.trim());
      setRes(r);
      if (r.host && !name) setName(K.addressText(r.host, r.port));
    } catch (e) {
      setRes({ address: addr, host: '', port: 0, webPort: 0, error: (e as Error).message, stockKiwisdr: false } as KiwiProbed);
    } finally {
      setBusy(false);
    }
  };
  const save = async (andListen: boolean) => {
    if (!res?.host) return;
    setBusy(true);
    try {
      const label = name.trim() || K.addressText(res.host, res.port);
      const address = K.addressText(res.host, res.port);
      // (the choice made for it by its address, now its id's)
      const who = kiwictl.choiceFor({ boxId: 0, label, address });
      const r = await kiwictl.save({ label, host: res.host, port: res.port, webPort: res.webPort, origin: 'manual' });
      notify(`${label} saved${r.note ? `: ${r.note}` : ''}`);
      kiwictl.choose({ boxId: r.id, label, address }, who);
      if (andListen) kiwictl.listen({ boxId: r.id, label, address }, who);
    } catch (e) {
      notify(`Not saved: ${(e as Error).message}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="ub-add">
      <label className="rot-row">
        Address
        <input
          className="ub-addr"
          value={addr}
          placeholder="192.168.1.40, kiwisdr.local:9073, http://192.168.1.40:8073/"
          spellCheck={false}
          aria-label="The box’s address"
          onChange={(e) => (setAddr(e.target.value), setRes(null))}
          onKeyDown={(e) => e.key === 'Enter' && void check()}
        />
        <button className="btn primary" disabled={busy || !parsed || !full} onClick={() => void check()}>
          {busy && !res ? 'Checking…' : 'Check'}
        </button>
      </label>
      {addr.trim() && <p className={`kw-addr-note ${parsed ? 'dim' : 'warn-text'}`}>{K.addressNote(addr)}</p>}
      {res && <ProbeResult res={res} boxes={boxes} full={full} busy={busy} name={name} onName={setName} onSave={(l) => void save(l)} />}
    </div>
  );
}

/** What answered at an address: the box and Save / Listen; a stock KiwiSDR, or nothing of ours, said so. */
export function ProbeResult({
  res,
  boxes,
  full,
  busy,
  name,
  onName,
  onSave,
}: {
  res: KiwiProbed;
  boxes: KiwiBox[];
  full: boolean;
  busy: boolean;
  name: string;
  onName: (n: string) => void;
  onSave: (andListen: boolean) => void;
}) {
  const demods = useStore((x) => x.kiwiDemod);
  if (res.stockKiwisdr)
    return (
      <div className="ub-card" role="status">
        <p className="warn-text">This is a KiwiSDR running its stock software: hl2trx needs it to run kiwi-offload.</p>
        <p className="dim">
          kiwi-offload replaces the KiwiSDR’s software, installed from its page. <FirmwareLink />
        </p>
      </div>
    );
  if (res.error || !res.host)
    return (
      <div className="ub-card" role="status">
        <p className="warn-text">{res.error || 'Nothing answered'}</p>
        <p className="dim">
          Not a KiwiSDR (Offload): it needs a KiwiSDR running the kiwi-offload firmware. <FirmwareLink />
        </p>
      </div>
    );
  const i = res.info;
  const address = K.addressText(res.host, res.port);
  const s = K.savedAs(boxes, res.host, res.port);
  const who = K.choiceFor(demods, s ? { boxId: s.id, label: s.label } : { boxId: 0, label: address, address });
  return (
    <div className="ub-card" role="status">
      <div>
        <SourceMark kind="kiwi" size={14} /> <b>{address}</b>{' '}
        <a className="kw-link" href={K.kwebUrl(res.host, res.webPort)} target="_blank" rel="noopener noreferrer">
          its page ↗
        </a>
      </div>
      <div className="dim">{K.infoLine(i)}</div>
      {i?.board && <div className="dim">Board: {i.board}{i.fpgaBuild ? ` · FPGA ${i.fpgaBuild}` : ''}</div>}
      {i?.hostAttached && (
        <p className={who === 'box' ? 'dim' : 'warn-text'}>
          {who === 'box' ? `kbridge ${K.useOf(i).text}: not needed while the KiwiSDR demodulates.` : `${K.useOf(i).text}: a receiver here waits until it’s free.`}
        </p>
      )}
      {K.timeNote(i?.timeSource ?? '') && <p className="dim">{K.timeNote(i!.timeSource)}</p>}
      <BoxDemod box={s ? { boxId: s.id, label: s.label, address } : { boxId: 0, label: address, address }} full={full} short={false} />
      {s ? (
        <div className="rot-row">
          <span className="dim">Saved as {s.label}.</span>
          <button className="btn primary" disabled={!full} onClick={() => kiwictl.listen({ boxId: s.id, label: s.label, address })}>
            Listen
          </button>
        </div>
      ) : (
        <>
          <label className="rot-row">
            Name here
            <input value={name} maxLength={60} onChange={(e) => onName(e.target.value)} />
          </label>
          <div className="rot-row">
            <button className="btn primary" disabled={busy || !full} onClick={() => onSave(true)}>
              Save and listen
            </button>
            <button className="btn" disabled={busy || !full} onClick={() => onSave(false)}>
              Save
            </button>
            <button className="btn" disabled={busy || !full} title="Listen without saving it" onClick={() => kiwictl.listen({ boxId: 0, label: name.trim() || address, address })}>
              Just listen
            </button>
          </div>
        </>
      )}
    </div>
  );
}

/** The receiver's source, beside its dial: which box, how it's doing (its GPS, an overload), and the way back. */
export function KiwiBadge({ r, update }: { r: ReceiverState; update?: (p: Partial<ReceiverParams>) => void }) {
  const st = r.kiwi!;
  const [now, setNow] = useState(Date.now());
  const [opts, setOpts] = useState(false);
  const box = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, []);
  // (its details close on a click elsewhere, or Escape)
  useEffect(() => {
    if (!opts) return;
    const out = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpts(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpts(false);
    window.addEventListener('pointerdown', out, true);
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('pointerdown', out, true);
      window.removeEventListener('keydown', esc);
    };
  }, [opts]);
  const time = K.timeNote(st.timeSource);
  const onBox = K.whoOf(st.demod) === 'box';
  return (
    <span ref={box} className={`ub-badge ub-${K.phaseClass(st)}`} role="status" aria-label={`KiwiSDR (Offload) receiver ${st.label}`}>
      <button className="ub-name" title={K.badgeTitle(st, now)} onClick={() => setOpts(!opts)}>
        <SourceMark kind="kiwi" size={12} /> {st.label}
      </button>
      {onBox && (
        <span className="kw-onbox" title="Demodulated by the KiwiSDR (its web server, as a listener): fewer controls">
          {K.BOX_MARK}
        </span>
      )}
      <span className="ub-state" title={K.phaseText(st, now)}>
        {K.phaseText(st, now)}
      </span>
      {st.overload && (
        <span className="kw-ovl" title="The box’s ADC overloaded in the last second: its attenuator (on the box’s admin page), or less antenna">
          OVL
        </span>
      )}
      {time && st.phase === Phase.LIVE && (
        <span className="kw-time" title={time}>
          no GPS fix
        </span>
      )}
      {K.resumable(st) && (
        <button className="btn primary" title="Connect to the box again: the same receiver (its tuning, decoders and mix kept)" onClick={() => kiwictl.resume(r.receiverId)}>
          Resume
        </button>
      )}
      {st.phase === Phase.RETRYING && (
        <button className="btn" onClick={() => kiwictl.resume(r.receiverId)}>
          Retry now
        </button>
      )}
      {opts && <KiwiDetails r={r} now={now} update={update} />}
    </span>
  );
}

/** The badge's details: the box and its page, hear while transmitting, who demodulates it (switched here), its slice
 * and link (or, the box demodulating, kweb's source and codec), its GPS. */
export function KiwiDetails({ r, now, update }: { r: ReceiverState; now: number; update?: (p: Partial<ReceiverParams>) => void }) {
  const st = r.kiwi!;
  const boxes = useStore((s) => s.kiwiBoxes);
  const saved = st.boxId ? boxes.find((b) => b.id === st.boxId) : undefined;
  // (its page: from the address it's connected at; a saved box's as saved until then)
  const page = K.rxPage(st) ?? (saved ? K.kwebUrl(saved.host, saved.webPort) : null);
  const where = st.address || (saved ? K.addressText(saved.host, saved.port) : '');
  const time = K.timeNote(st.timeSource);
  const slice = K.sliceText(st);
  const link = K.linkText(st);
  // (the box demodulating it: kweb's source and codec instead of the slice and the link)
  const onBox = K.whoOf(st.demod) === 'box';
  const boxed = K.boxText(st);
  return (
    <span className="ub-opts">
      <span className="ub-opts-head">
        <b>
          <SourceMark kind="kiwi" size={12} /> KiwiSDR (Offload){onBox && ` · ${K.BOX_MARK}`} · {st.label}
        </b>
        {where && (
          <span className="dim ub-url">
            {where}{' '}
            {page && (
              <a className="kw-link" href={page} target="_blank" rel="noopener noreferrer">
                its page ↗
              </a>
            )}
          </span>
        )}
      </span>
      <span className="dim">{K.phaseText(st, now)}</span>
      {update && (
        <label title="Hear it while you transmit: your own signal as the box hears it. Off: muted while transmitting, as the radio’s receivers are.">
          <input type="checkbox" checked={!!r.params?.keepDuringTx} onChange={(e) => update({ keepDuringTx: e.target.checked })} /> Hear while transmitting
        </label>
      )}
      <DemodChoice value={K.whoOf(st.demod)} short onChange={(w) => kiwictl.setDemod(r.receiverId, w)} />
      {onBox && boxed && <span className="dim">On the box: {boxed}</span>}
      {!onBox && slice && <span className="dim">Slice: {slice}</span>}
      {!onBox && link && <span className="dim">Link: {link}</span>}
      {(st.gpsState || st.timeSource) && <span className="dim">{K.gpsText(st)}</span>}
      {time && <span className="warn-text">{time}</span>}
      {st.overload && <span className="warn-text">ADC overload in the last second</span>}
      <span className="dim kw-opts-note">
        {onBox
          ? 'The KiwiSDR demodulates (this server a listener on its web page, sharing it with its other listeners): its modes, ±12 kHz, its AGC and noise blanker; noise reduction, EQ, the squelch and decoders run here.'
          : 'Every receiver control works here: the box sends raw I/Q and this server runs the receiver.'}
      </span>
      <span className="dim">
        A KiwiSDR running kiwi-offload. <FirmwareLink />
      </span>
    </span>
  );
}
