// An SSTV decoder's window (rendered into its pop-out by App): the receiver's letter and frequency, Lossless, Stop; a
// warning when the receiver is in neither USB nor LSB; the receiver's state (listening, or the mode coming in, its
// lines, syncs, tuning offset, signal to noise) and what it says; how it receives (by the header, or a mode forced from
// the sync pulses; speck removal; Keep now); the picture coming in, line by line (or one picked from the gallery); the
// gallery of pictures kept (received, with the callsign of an FSK ID after it, and sent), on the server; and sending:
// a picture (chosen, dropped on the window or pasted), a template over it (the designer: SstvDesigner.tsx), the QSO's
// callsign and report, how it will go in the mode chosen (made here at the mode's size, and sent as it is), Send, Halt,
// the level and how far it has got. Reply on a received picture gets the answer ready: its callsign, a report from its
// signal to noise, the Report template and its mode. The receiver runs in the main window (engine/decoders/sstv.ts), so it goes on
// with this window closed.

import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { notify, useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as D from '../engine/decoders/spec';
import { MAX_SEND_BYTES, type SstvInstance, type SstvPic, type SstvState } from '../engine/decoders/sstv';
import * as T from '../engine/decoders/sstvtpl';
import { SstvDesigner } from './SstvDesigner';
import { modeList, onPoolState, type SstvModeInfo } from '../engine/decoders/sstvpool';
import * as P from '../engine/prefs';
import { RxTuning } from './PopoutBar';
import { Mode } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import { Toggle } from './controls';

const NONE: SstvState = { status: 'loading', message: '', rx: { receiving: false, mode: null, vis: 0, offset: 0, lines: 0, total: 0, syncs: 0, ppm: 0, snr: null }, live: null, pics: [], tx: 'idle' };
const noSub = () => () => {};
const noGet = () => NONE;
const khz = (hz: number) => (hz / 1e3).toFixed(2);
const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16);
const ymdhm = (ms: number) => new Date(ms).toISOString().slice(0, 16).replace('T', ' ');

function useInstance(rx: number): SstvInstance | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.sstvInstance(rx);
}

/** The modes, once the receiver's module is in. */
function useModes(): SstvModeInfo[] {
  return useSyncExternalStore(onPoolState, modeList);
}

const secs = (s: number) => (s >= 60 ? `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, '0')}` : `${Math.round(s)} s`);

export function SstvWindow({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'sstv' ? spec0 : undefined;
  const receivers = useStore((s) => s.receivers);
  const r = receivers[rx];
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  const modes = useModes();
  const rootRef = useRef<HTMLDivElement>(null);
  // (a picture from the gallery shown in place of the one coming in; null: the one coming in)
  const [picked, setPicked] = useState<SstvPic | null>(null);
  // (the templates and backgrounds kept on the server; null: not read yet)
  const [entries, setEntries] = useState<T.TplEntry[] | null>(null);
  const [backgrounds, setBackgrounds] = useState<T.BgInfo[]>([]);
  // (the QSO: the other station, the report sent, the picture being answered)
  const [qso, setQso] = useState<Qso>(QSO0);
  useEffect(() => {
    let on = true;
    T.listTemplates().then(
      (l) => on && setEntries(l),
      (e) => on && (setEntries([]), notify(`The SSTV templates couldn’t be read: ${(e as Error).message}`)),
    );
    T.listBackgrounds().then(
      (l) => on && setBackgrounds(l),
      () => {},
    );
    return () => {
      on = false;
    };
  }, []);

  const ids = Object.keys(receivers).map(Number);
  const L = r ? V.letter(ids, rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const p = r?.params;
  const sideband = p?.mode === Mode.USB || p?.mode === Mode.LSB;
  const radio = useRadioName();
  useEffect(() => {
    const doc = rootRef.current?.ownerDocument;
    if (doc) doc.title = `SSTV · ${L} ${khz(dial)} kHz · ${radio}`;
  }, [L, dial, radio]);
  // (a picture starting: back to the one coming in)
  useEffect(() => {
    if (st.rx.receiving) setPicked(null);
  }, [st.rx.receiving]);

  if (!spec) return <div className="decwin" ref={rootRef} />;
  const o = spec.opts;
  const set = (ch: Partial<D.SstvOpts>) => decwin.update(rx, (s) => (s.kind === 'sstv' ? { ...s, opts: D.cleanSstv({ ...s.opts, ...ch }) } : s));
  const name = (id: string | null) => (id ? (modes.find((m) => m.id === id)?.name ?? id) : '');
  const reply = (pic: SstvPic) => {
    setQso({ to: pic.call ?? '', rst: T.rsv(pic.snr ?? null, pic.dbm ?? null, pic.dialHz), answer: pic });
    const report = entries?.find((e) => e.tpl.name === 'Report')?.key;
    set({ ...(report ? { tpl: report } : {}), ...(modes.some((m) => m.id === pic.mode) ? { txMode: pic.mode } : {}) });
  };

  const rs = st.rx;
  let status: string;
  if (st.status === 'error') status = `The receiver failed: ${st.error ?? 'unknown'}${/fetch|404|wasm/i.test(st.error ?? '') ? ' (this build has no SSTV receiver: npm run build-sstv)' : ''}`;
  else if (st.status === 'loading') status = 'Loading the SSTV receiver…';
  else status = st.message;

  return (
    <div className="decwin sstv-win" ref={rootRef}>
      <div className="decbar" role="group" aria-label={`SSTV on ${L}`}>
        <span className="popbar-id on" title={`Decoding receiver ${L}`}>
          {L}
        </span>
        <RxTuning rx={rx} />
        <label className="dec-check" title="The receiver's audio uncompressed (PCM, 12 kHz, ~190 kb/s) while it decodes: Opus smears the picture">
          <input type="checkbox" checked={spec.lossless} onChange={(e) => decwin.update(rx, (s) => ({ ...s, lossless: e.target.checked }))} />
          Lossless
        </label>
        <button className="btn dec-stop" title={`Stop decoding ${L} (closes this window)`} onClick={() => decwin.detach(rx)}>
          Stop
        </button>
      </div>
      {p && !sideband && (
        <div className="dec-warn" role="status">
          <span>
            {L} is in {(p.mode !== undefined && Mode[p.mode]) || 'another mode'}: SSTV is received and sent on USB or LSB (LSB below 10 MHz, as it goes there)
          </span>
          <button className="btn" title={`Set ${L} to ${dial < 10e6 ? 'LSB' : 'USB'}`} onClick={() => decwin.tuneToSstv(rx, dial)}>
            Fix
          </button>
        </div>
      )}
      <div className="dec-status sstv-status">
        <span className={`sstv-state ${rs.receiving ? 'on' : ''}`} title="Receiving: a picture is coming in; else listening for one (its header, or the sync pulses of a mode)">
          {rs.receiving ? 'RECEIVING' : 'listening'}
        </span>
        {rs.receiving && (
          <>
            <span className="cw-measure" title={rs.vis > 0 ? `By its header (VIS ${rs.vis})` : 'From its sync pulses'}>
              <b>{name(rs.mode)}</b>
            </span>
            <span className="cw-measure" title="Lines received, of the picture's">
              {rs.lines}/{rs.total}
            </span>
            <span className="cw-measure" title="Sync pulses found, of the lines so far">
              sync {rs.syncs}
            </span>
            <span className="cw-measure" title="How far off tune the station is (the receiver follows it)">
              {rs.offset >= 0 ? '+' : '−'}
              {Math.abs(Math.round(rs.offset))} Hz
            </span>
            {rs.snr !== null && (
              <span className="cw-measure" title="Signal to noise, in 3 kHz">
                <b>{Math.round(rs.snr)}</b> dB
              </span>
            )}
          </>
        )}
        <span className={`cw-status-text ${st.status === 'error' ? 'dec-err' : ''}`}>{status}</span>
      </div>
      <div className="txrow sstv-opts">
        <label className="txn" title="Receive by the picture's header (VIS), or the mode recognised from its sync pulses (Auto); or always this mode, from its sync pulses (for a header missed or damaged)">
          Receive
          <select value={o.force} onChange={(e) => set({ force: e.target.value })}>
            <option value="">Auto (by the header)</option>
            {modes.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name}
              </option>
            ))}
          </select>
        </label>
        <Toggle on={o.nr} label="Specks" title="Take out single-pixel specks (QRM, static crashes)" onChange={(v) => set({ nr: v })} />
        <button className="btn" disabled={!rs.receiving} onClick={() => inst?.finish()} title="End the picture coming in and keep it as it is">
          Keep now
        </button>
        {picked && (
          <button className="btn" onClick={() => setPicked(null)} title="Show the picture coming in (or the last received)">
            Live
          </button>
        )}
      </div>
      <div className="sstv-main">
        <div className="sstv-view">{picked && inst ? <PicView inst={inst} pic={picked} onReply={reply} /> : <LiveView st={st} />}</div>
        <Gallery inst={inst} st={st} picked={picked} onPick={setPicked} />
      </div>
      <SstvSend
        rx={rx}
        L={L}
        inst={inst}
        st={st}
        modes={modes}
        txMode={o.txMode}
        setTxMode={(m) => set({ txMode: m })}
        tplKey={o.tpl}
        setTpl={(k) => set({ tpl: k })}
        entries={entries}
        setEntries={setEntries}
        backgrounds={backgrounds}
        setBackgrounds={setBackgrounds}
        qso={qso}
        setQso={setQso}
        sideband={sideband}
        lsb={p?.mode === Mode.LSB}
        root={rootRef}
      />
    </div>
  );
}

/** The picture coming in (or the last received). */
function LiveView({ st }: { st: SstvState }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const live = st.live;
  useEffect(() => {
    const c = ref.current;
    if (!c || !live) return;
    if (c.width !== live.w || c.height !== live.h) {
      c.width = live.w;
      c.height = live.h;
    }
    c.getContext('2d')?.putImageData(new ImageData(new Uint8ClampedArray(live.data), live.w, live.h), 0, 0);
  }, [live]);
  if (!live) return <div className="sstv-empty">No picture yet: one comes in here, line by line, as it’s received.</div>;
  return <canvas ref={ref} className="sstv-canvas" />;
}

/** The QSO a picture is sent in: the other station, the report sent, the picture being answered. */
interface Qso {
  to: string;
  rst: string;
  answer: SstvPic | null;
}
const QSO0: Qso = { to: '', rst: '595', answer: null };

/** A picture from the gallery, its details under it (a received one: Reply). */
function PicView({ inst, pic, onReply }: { inst: SstvInstance; pic: SstvPic; onReply: (p: SstvPic) => void }) {
  const url = usePicUrl(inst, pic);
  return (
    <div className="sstv-picked">
      {url ? <img className="sstv-canvas" src={url} alt={`${pic.name}${pic.call ? ` from ${pic.call}` : ''}`} /> : <div className="sstv-empty">Loading…</div>}
      <div className="sstv-picked-info">
        {pic.sent ? 'Sent' : 'Received'} {ymdhm(pic.atMs)} UTC on {khz(pic.dialHz)} kHz · {pic.name}
        {pic.call ? ` · ${pic.call}` : ''}
        {pic.snr != null ? ` · ${Math.round(pic.snr)} dB` : ''}
        {pic.partial ? ' · cut short' : ''}
        {!pic.sent && (
          <button className="btn sstv-reply" onClick={() => onReply(pic)} title="Get the answer ready: its callsign, a report (RSV: readability and video from its signal to noise, strength from the S-meter while it came in), the Report template and its mode (nothing is sent)">
            Reply
          </button>
        )}
      </div>
    </div>
  );
}

function usePicUrl(inst: SstvInstance | undefined, pic: SstvPic): string | null {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let on = true;
    setUrl(null);
    void inst?.url(pic).then((u) => on && setUrl(u));
    return () => {
      on = false;
    };
  }, [inst, pic]);
  return url;
}

function Thumb({ inst, pic, picked, onPick }: { inst: SstvInstance; pic: SstvPic; picked: boolean; onPick: () => void }) {
  const url = usePicUrl(inst, pic);
  const file = `${new Date(pic.atMs).toISOString().slice(0, 19).replace(/[-:]/g, '').replace('T', '-')}-${pic.mode}${pic.call ? `-${pic.call.replace(/\//g, '_')}` : ''}.png`;
  return (
    <div className={`sstv-thumb ${picked ? 'on' : ''} ${pic.sent ? 'sent' : ''}`}>
      <button className="sstv-thumb-pic" onClick={onPick} title={`${pic.sent ? 'Sent' : 'Received'} ${ymdhm(pic.atMs)} UTC, ${khz(pic.dialHz)} kHz: ${pic.name}${pic.call ? `, ${pic.call}` : ''} (show it)`}>
        {url ? <img src={url} alt="" /> : <span />}
      </button>
      <div className="sstv-thumb-info">
        <span className="sstv-thumb-call">{pic.call ?? (pic.sent ? 'sent' : '')}</span>
        <span>
          {hhmm(pic.atMs)} {pic.mode.toUpperCase()}
          {pic.partial ? '*' : ''}
        </span>
        {url && (
          <a className="sstv-thumb-act" href={url} download={file} title="Save the picture (PNG)">
            ⤓
          </a>
        )}
        <button className="sstv-thumb-act" title="Delete the picture (from the server)" onClick={() => void inst.remove(pic)}>
          ×
        </button>
      </div>
    </div>
  );
}

function Gallery({ inst, st, picked, onPick }: { inst: SstvInstance | undefined; st: SstvState; picked: SstvPic | null; onPick: (p: SstvPic) => void }) {
  return (
    <div className="sstv-gallery" aria-label="Pictures kept">
      {st.picsError && <div className="dec-warn sstv-galerr">{st.picsError}</div>}
      {st.pics.length === 0 && <div className="sstv-empty">Pictures received and sent are kept here, on the server.</div>}
      {inst && st.pics.map((p) => <Thumb key={p.key} inst={inst} pic={p} picked={picked?.key === p.key} onPick={() => onPick(p)} />)}
    </div>
  );
}

function SstvSend({
  rx,
  L,
  inst,
  st,
  modes,
  txMode,
  setTxMode,
  tplKey,
  setTpl,
  entries,
  setEntries,
  backgrounds,
  setBackgrounds,
  qso,
  setQso,
  sideband,
  lsb,
  root,
}: {
  rx: number;
  L: string;
  inst: SstvInstance | undefined;
  st: SstvState;
  modes: SstvModeInfo[];
  txMode: string;
  setTxMode: (m: string) => void;
  tplKey: string;
  setTpl: (k: string) => void;
  entries: T.TplEntry[] | null;
  setEntries: (e: T.TplEntry[]) => void;
  backgrounds: T.BgInfo[];
  setBackgrounds: (b: T.BgInfo[]) => void;
  qso: Qso;
  setQso: (q: Qso) => void;
  sideband: boolean;
  lsb: boolean;
  root: React.RefObject<HTMLDivElement | null>;
}) {
  const receivers = useStore((s) => s.receivers);
  const selectedRx = useStore((s) => s.selectedRx);
  const txRx = useStore((s) => s.txRx);
  const [level, setLevel] = useState(() => P.get('sstvLevel'));
  const [file, setFile] = useState<Blob | null>(null);
  const [shown, setShown] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const [chosen, setChosen] = useState<ImageBitmap | null>(null);
  const [pics, setPics] = useState<T.Pictures>(() => new Map());
  const [designing, setDesigning] = useState(false);
  // (the minute, for a template's time)
  const [minute, setMinute] = useState(() => Math.floor(Date.now() / 60_000));
  const ids = Object.keys(receivers).map(Number);
  const txId = V.txReceiver(ids, selectedRx, txRx);
  const here = txId === rx;
  const onAir = st.tx !== 'idle';
  const m = modes.find((x) => x.id === txMode);
  const tpl = entries?.find((e) => e.key === tplKey)?.tpl ?? null;
  const needsPic = !tpl || tpl.bg.kind === 'picture';
  const can = here && sideband && !!inst && (!!file || !needsPic) && !onAir;

  useEffect(() => {
    const t = setInterval(() => setMinute(Math.floor(Date.now() / 60_000)), 5_000);
    return () => clearInterval(t);
  }, []);

  // The picture chosen, opened.
  useEffect(() => {
    if (!file) return setChosen(null);
    let on = true;
    let bmp: ImageBitmap | null = null;
    createImageBitmap(file).then(
      (b) => {
        if (!on) return b.close();
        bmp = b;
        setChosen(b);
      },
      () => {
        if (!on) return;
        setFile(null);
        notify('That file isn’t a picture this browser can open');
      },
    );
    return () => {
      on = false;
      bmp?.close();
    };
  }, [file]);

  // The pictures templates draw (backgrounds, picture objects; the picture being answered), loaded once each.
  const answerKey = qso.answer?.key ?? '';
  const cache = useRef(new Map<string, Promise<ImageBitmap | null>>());
  const answerRef = useRef(qso.answer);
  answerRef.current = qso.answer;
  const loadPic = useCallback(
    (src: string): Promise<ImageBitmap | null> => {
      const id = src === 'their' ? `their|${answerKey}` : src;
      let p = cache.current.get(id);
      if (!p) {
        p = (async () => {
          let bytes: Blob | null = null;
          if (src.startsWith('bg:')) {
            const b = await T.backgroundBytes(src.slice(3));
            if (b) bytes = new Blob([b]);
          } else if (src === 'their' && answerRef.current && inst) {
            const u = await inst.url(answerRef.current);
            if (u) bytes = await fetch(u).then((r) => r.blob(), () => null);
          }
          return bytes ? createImageBitmap(bytes).catch(() => null) : null;
        })();
        cache.current.set(id, p);
      }
      return p;
    },
    [answerKey, inst],
  );
  const wanted = (tpl ? T.picturesOf(tpl) : []).join('|');
  useEffect(() => {
    let on = true;
    const need = wanted ? wanted.split('|') : [];
    void Promise.all(need.map(async (src) => [src, await loadPic(src)] as const)).then((l) => on && setPics(new Map(l)));
    return () => {
      on = false;
    };
  }, [wanted, loadPic]);

  const vars: T.Vars = {
    my: inst?.call() ?? '',
    grid: inst?.locator() ?? '',
    their: qso.to.trim().toUpperCase(),
    rst: qso.rst.trim(),
    hz: inst?.dialHz() ?? 0,
    nowMs: minute * 60_000,
    snr: qso.answer?.snr ?? null,
    offset: qso.answer?.offset ?? null,
    ppm: qso.answer?.ppm ?? null,
  };
  const varsKey = JSON.stringify(vars);
  const doc = root.current?.ownerDocument ?? document;

  // The picture as it will go: made here at the mode's size, the template over it (what's sent).
  useEffect(() => {
    if (!m || (needsPic && !chosen)) return setShown(null);
    let on = true;
    let url: string | null = null;
    T.compose(doc, tpl, m.w, m.h, chosen, JSON.parse(varsKey) as T.Vars, pics).then(
      (b) => {
        if (!on) return;
        url = URL.createObjectURL(b);
        setShown(url);
      },
      () => on && setShown(null),
    );
    return () => {
      on = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [m, chosen, tpl, needsPic, varsKey, pics, doc]);

  // A picture dropped on the window, or pasted into it.
  useEffect(() => {
    const el = root.current;
    const doc = el?.ownerDocument;
    if (!el || !doc) return;
    const take = (f: File | null | undefined) => {
      if (!f) return false;
      if (!f.type.startsWith('image/')) {
        notify('That isn’t a picture');
        return true;
      }
      setFile(f);
      return true;
    };
    const over = (e: DragEvent) => {
      if (e.dataTransfer?.types.includes('Files')) e.preventDefault();
    };
    const drop = (e: DragEvent) => {
      if (take(e.dataTransfer?.files[0])) e.preventDefault();
    };
    const paste = (e: ClipboardEvent) => {
      const f = [...(e.clipboardData?.files ?? [])].find((x) => x.type.startsWith('image/'));
      if (f && take(f)) e.preventDefault();
    };
    el.addEventListener('dragover', over);
    el.addEventListener('drop', drop);
    doc.addEventListener('paste', paste);
    return () => {
      el.removeEventListener('dragover', over);
      el.removeEventListener('drop', drop);
      doc.removeEventListener('paste', paste);
    };
  }, [root]);

  // (how far it has got, while on the air)
  useEffect(() => {
    if (st.tx !== 'on') return;
    const t = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(t);
  }, [st.tx]);

  const makeTx = () => {
    const s = useStore.getState();
    if (s.tx?.keyed) return notify('Not while transmitting');
    if (s.txRx !== null && s.txRx in s.receivers) s.set({ txRx: rx === s.selectedRx ? null : rx });
    else s.set({ selectedRx: rx });
  };
  const send = async () => {
    if (!inst || !m) return;
    let pic: Blob;
    try {
      // (made again now: the time as it goes)
      pic = await T.compose(doc, tpl, m.w, m.h, chosen, { ...vars, nowMs: Date.now() }, pics);
    } catch {
      return notify('Not sent: the picture couldn’t be made');
    }
    const why = await inst.send(pic);
    if (why) notify(`Not sent: ${why}`);
  };

  const tL = txId !== null ? V.letter(ids, txId) : '';
  const total = st.txStartMs && st.txEndMs ? (st.txEndMs - st.txStartMs) / 1000 : (m?.secs ?? 0);
  const done = st.tx === 'on' && st.txStartMs ? Math.max(0, Math.min(total, (now - st.txStartMs) / 1000)) : 0;
  return (
    <div className="cw-send sstv-send">
      {!here && (
        <div className="cw-send-note">
          <span>{txId === null ? 'No receiver transmits.' : `The transmitter is on ${tL}.`}</span>
          <button className="btn" onClick={makeTx} title={`Transmit on ${L}, so a picture sent here goes out on its frequency`}>
            Transmit on {L}
          </button>
        </div>
      )}
      {st.txError && <div className="dec-warn rtty-txerr">Not sent: {st.txError}</div>}
      <div className="sstv-send-row">
        <div className="sstv-send-pic" title="The picture as it will go: the middle of it at the mode's shape, the template over it">
          {shown ? <img src={shown} alt="To send" /> : <span>Choose a picture, drop one here or paste one</span>}
        </div>
        <div className="sstv-send-ctl">
          <div className="cw-send-row">
            <label className="btn sstv-file" title={`A picture to send (any the browser opens; up to ${MAX_SEND_BYTES >> 20} MB goes as it is)`}>
              Picture…
              <input
                type="file"
                accept="image/*"
                onChange={(e) => {
                  const f = e.target.files?.[0];
                  if (f) setFile(f);
                  e.target.value = '';
                }}
              />
            </label>
            <label className="txn" title="The mode it goes in (its size and how long it takes); one longer than the transmit time-out (Radios → Transmit limits) is refused">
              <select value={txMode} onChange={(e) => setTxMode(e.target.value)} disabled={onAir}>
                {modes.map((x) => (
                  <option key={x.id} value={x.id}>
                    {x.name} · {x.w}×{x.h} · {secs(x.secs)}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="cw-send-row">
            <label className="txn" title="The template over the picture (its text filled in when it's sent)">
              <select value={tpl ? tplKey : ''} onChange={(e) => setTpl(e.target.value)} disabled={onAir || !entries}>
                <option value="">No template</option>
                {(entries ?? []).map((e) => (
                  <option key={e.key} value={e.key}>
                    {e.tpl.name}
                  </option>
                ))}
              </select>
            </label>
            <button className="btn" disabled={!entries || !m} onClick={() => setDesigning(true)} title="Make and change templates (kept on the server)">
              Design…
            </button>
            <label className="txn sstv-qso" title="The other station (%C)">
              To
              <input value={qso.to} maxLength={16} spellCheck={false} onChange={(e) => setQso({ ...qso, to: e.target.value })} placeholder="call" />
            </label>
            <label className="txn sstv-qso sstv-rst" title="The report sent (%R): RSV, worked out by Reply from the picture answered (its S/N and the S-meter); change it as you like">
              Report
              <input value={qso.rst} maxLength={8} spellCheck={false} onChange={(e) => setQso({ ...qso, rst: e.target.value })} />
            </label>
            {qso.answer && (
              <span className="sstv-answer" title={`The picture answered: its report (%S %O %K %Q) and its picture (a template's picture object) — ${T.reportLine(qso.answer.snr ?? null, qso.answer.offset ?? null, qso.answer.ppm ?? null) || 'no report'}`}>
                re {qso.answer.call ?? qso.answer.name} {hhmm(qso.answer.atMs)}
                <button className="sstv-thumb-act" onClick={() => setQso({ ...qso, answer: null })} title="Answering no picture">
                  ×
                </button>
              </span>
            )}
          </div>
          <div className="cw-send-row">
            <button className="btn" disabled={!can} onClick={() => void send()} title={`Send it${lsb ? ' (on LSB, as the receiver is)' : ''}, our callsign after it (FSK ID)`}>
              Send
            </button>
            <button className={`btn ${onAir ? 'rtty-halt' : ''}`} disabled={!onAir} onClick={() => inst?.halt()} title="Stop now">
              Halt
            </button>
            <label className="cw-send-wpm" title="The level, from the transmitter's drive (dB)">
              <input
                type="range"
                min={-30}
                max={0}
                step={1}
                value={level}
                onChange={(e) => {
                  const v = Number(e.target.value);
                  setLevel(v);
                  P.put('sstvLevel', v);
                }}
              />
              {level} dB
            </label>
            <span className={`rtty-txstate ${onAir ? 'on' : ''}`}>{st.tx === 'starting' ? 'keying…' : st.tx === 'on' ? 'ON AIR' : ''}</span>
          </div>
          {st.tx === 'on' && (
            <div className="sstv-progress" title={st.txSent ?? ''}>
              <div style={{ width: `${total > 0 ? (100 * done) / total : 0}%` }} />
              <span>
                {secs(done)} / {secs(total)}
              </span>
            </div>
          )}
          {!onAir && (
            <div className="sstv-send-hint">
              {!here ? `Transmit on ${L} to send` : !sideband ? `Set ${L} to USB or LSB to send` : needsPic && !file ? 'No picture chosen' : m ? `${m.name}: ${secs(m.secs)}, then the callsign` : ''}
            </div>
          )}
        </div>
      </div>
      {designing && entries && m && (
        <SstvDesigner
          entries={entries}
          setEntries={setEntries}
          current={tplKey}
          onChoose={setTpl}
          W={m.w}
          H={m.h}
          vars={vars}
          chosen={chosen}
          loadPic={loadPic}
          backgrounds={backgrounds}
          setBackgrounds={setBackgrounds}
          onClose={() => setDesigning(false)}
        />
      )}
    </div>
  );
}
