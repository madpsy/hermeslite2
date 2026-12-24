// Recording: what the speaker plays (the receivers' mix at the volume heard), with the operator's side mixed in while
// keyed if asked (a QSO's both sides): the transmitted audio as the TX monitor has it (the I/Q as sent, demodulated:
// voice after the chain, a data mode's tones, a program's audio), compressed by the browser and kept when it stops.

import { notify, useStore } from '../store';
import * as R from '../engine/recorder';
import * as tune from './tunectl';
import { MONITOR_LEAD_S, txHeard } from '../engine/monitor';
import { MODES } from './Receiver';
import * as P from '../engine/prefs';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';

let cur: { rec: MediaRecorder; chunks: Blob[]; stop: () => void; label: string; mime: string; since: number; timer: number } | null = null;
/** The recording running: the QSOs logged in it. */
let qsos: R.RecQso[] = [];
/** The last one, for a QSO logged just after it: kept already (`id`), or waiting to see whether one comes. */
let last: { rec: Omit<R.Rec, 'id'>; blob: Blob; id: number | null; endMs: number } | null = null;

function where(): string {
  const st = useStore.getState();
  const id = st.selectedRx;
  if (id === null || !st.receivers[id]) return '';
  const mode = MODES.find(([m]) => m === st.receivers[id]?.params?.mode)?.[1] ?? '';
  return `${(tune.dialOf(id) / 1e6).toFixed(3)} MHz ${mode}`.trim();
}

/** Start recording (the audio must be on); null, or why not. */
export function start(withTx: boolean, byItself = false): string | null {
  if (cur) return null;
  const st = useStore.getState();
  const out = st.rxAudio;
  const ctx = out?.ctx;
  if (!out || !ctx || !out.running) return 'Start the audio first (click the spectrum)';
  if (typeof MediaRecorder === 'undefined') return 'This browser can’t record';
  const mime = R.pickMime((m) => MediaRecorder.isTypeSupported(m));
  if (!mime) return 'This browser can’t record audio in a format it can play back';
  const dest = ctx.createMediaStreamDestination();
  const untap = out.tap(dest);
  // The operator's side: the transmitted audio (the monitor's, played into the recording with a short jitter buffer),
  // only while keyed (rehearsing isn't on the air).
  let txGain: GainNode | null = null;
  let unsub = () => {};
  let unheard = () => {};
  if (withTx) {
    const g = new GainNode(ctx, { gain: useStore.getState().tx?.keyed ? 1 : 0 });
    g.connect(dest);
    txGain = g;
    let at = 0;
    unheard = txHeard.on((x) => {
      const now = ctx.currentTime;
      if (at < now + 0.005 || at > now + 4 * MONITOR_LEAD_S) at = now + MONITOR_LEAD_S;
      const b = ctx.createBuffer(1, x.length, 48000);
      b.copyToChannel(x as Float32Array<ArrayBuffer>, 0);
      const s = ctx.createBufferSource();
      s.buffer = b;
      s.connect(g);
      s.start(at);
      at += x.length / 48000;
    });
    unsub = useStore.subscribe((s, prev) => {
      if (s.tx?.keyed !== prev.tx?.keyed) g.gain.setTargetAtTime(s.tx?.keyed ? 1 : 0, ctx.currentTime, 0.01);
    });
  }
  const rec = new MediaRecorder(dest.stream, { mimeType: mime, audioBitsPerSecond: 64_000 });
  const chunks: Blob[] = [];
  rec.ondataavailable = (e) => e.data.size && chunks.push(e.data);
  const since = Date.now();
  const label = where();
  qsos = [];
  const mine = qsos;
  rec.onstop = () => {
    const blob = new Blob(chunks, { type: mime });
    const durationMs = Date.now() - since;
    if (blob.size === 0) return;
    const r = { startedMs: since, durationMs, mime, label, size: blob.size, ...(mine.length ? { qsos: mine } : {}) };
    last = { rec: r, blob, id: null, endMs: Date.now() };
    if (byItself && !mine.length && P.get('recQsoOnly')) return;
    void keep(last);
  };
  rec.onerror = (e) => {
    notify(`Recording stopped: ${(e as unknown as { error?: Error }).error?.message ?? 'the recorder failed'}`);
    stop();
  };
  rec.start(1000);
  const timer = window.setTimeout(() => stop(), R.MAX_MS);
  // Leaving the page would lose it (it is kept when it stops): the browser asks first; if it goes anyway, what can
  // be kept is tried.
  const ask = (e: BeforeUnloadEvent) => {
    e.preventDefault();
    e.returnValue = '';
  };
  const hide = () => stop();
  window.addEventListener('beforeunload', ask);
  window.addEventListener('pagehide', hide);
  cur = {
    rec,
    chunks,
    mime,
    label,
    since,
    timer,
    stop: () => {
      window.removeEventListener('beforeunload', ask);
      window.removeEventListener('pagehide', hide);
      untap();
      unsub();
      unheard();
      txGain?.disconnect();
    },
  };
  useStore.setState({ recording: { since, withTx } });
  return null;
}

/** A recording kept on the server (or its QSOs, known since, written with it). */
function keep(l: NonNullable<typeof last>): Promise<void> {
  // (one at a time: a QSO logged while it's being kept is written after)
  return (keeping = keeping.then(() => keepNow(l)));
}
let keeping: Promise<void> = Promise.resolve();
async function keepNow(l: NonNullable<typeof last>): Promise<void> {
  const again = l.id !== null;
  try {
    l.id = await R.save(l.rec, l.blob, l.id ?? undefined);
    const calls = l.rec.qsos?.map((q) => q.call).join(', ');
    if (!again) notify(`Recorded ${R.duration(l.rec.durationMs)}${calls ? ` with ${calls}` : ''}${l.rec.label ? ` on ${l.rec.label}` : ''} (Recordings…)`);
    useStore.setState({ recListVersion: useStore.getState().recListVersion + 1 });
  } catch (e) {
    notify(`The recording couldn’t be kept: ${(e as Error).message}`);
  }
}

/** A QSO logged from this page: the recording running, or just ended, is its. */
export function qsoLogged(q: { call: string; atMs: number }, now = Date.now()): void {
  const x: R.RecQso = { call: q.call, qsoMs: q.atMs, atMs: now };
  if (cur) {
    qsos.push(x);
    return;
  }
  if (!last || now - last.endMs > R.LATE_MS) return;
  last.rec = { ...last.rec, qsos: [...(last.rec.qsos ?? []), { ...x, atMs: Math.min(now, last.endMs) }] };
  void keep(last);
}

export function stop(): void {
  if (!cur) return;
  const c = cur;
  cur = null;
  window.clearTimeout(c.timer);
  if (c.rec.state !== 'inactive') c.rec.stop();
  c.stop();
  useStore.setState({ recording: null });
}

export function recording(): boolean {
  return cur !== null;
}

/** Recording on its own while the page runs (Recordings…: off unless chosen): a recording as the transmitter is
 * keyed, stopped after the idle time with nothing keyed. Returns the stop. */
export function runAuto(): () => void {
  const a = R.autoRecorder({
    auto: () => P.get('recAuto'),
    idleS: () => P.get('recIdleS'),
    recording,
    start: () => start(P.get('recTx'), true),
    stop,
    refused: (why) => notify(`Not recorded: ${why}`),
    setTimer: (f, ms) => window.setTimeout(f, ms),
    clearTimer: (id) => window.clearTimeout(id),
  });
  a.keyed(!!useStore.getState().tx?.keyed);
  const unsub = useStore.subscribe((s, prev) => {
    if (!!s.tx?.keyed !== !!prev.tx?.keyed) a.keyed(!!s.tx?.keyed);
  });
  const offQso = LB.onQso((q) => qsoLogged({ call: q.fields.CALL ?? '', atMs: LF.fromAdif(q.fields.QSO_DATE ?? '', q.fields.TIME_ON ?? '') }));
  return () => {
    unsub();
    offQso();
    a.dispose();
  };
}
