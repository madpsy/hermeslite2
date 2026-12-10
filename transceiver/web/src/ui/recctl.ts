// Recording: what the speaker plays (the receivers' mix at the volume heard), with the operator's microphone mixed in
// while keyed if asked (a QSO's both sides), compressed by the browser and kept when it stops.

import { notify, useStore } from '../store';
import * as R from '../engine/recorder';
import * as tune from './tunectl';
import * as txctl from './txctl';
import { MODES } from './Receiver';

let cur: { rec: MediaRecorder; chunks: Blob[]; stop: () => void; label: string; mime: string; since: number; timer: number } | null = null;

function where(): string {
  const st = useStore.getState();
  const id = st.selectedRx;
  if (id === null || !st.receivers[id]) return '';
  const mode = MODES.find(([m]) => m === st.receivers[id]?.params?.mode)?.[1] ?? '';
  return `${(tune.dialOf(id) / 1e6).toFixed(3)} MHz ${mode}`.trim();
}

/** Start recording (the audio must be on); null, or why not. */
export function start(withTx: boolean): string | null {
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
  // The operator's side: the microphone, heard only while keyed.
  let micSrc: MediaStreamAudioSourceNode | null = null;
  let micGain: GainNode | null = null;
  let unsub = () => {};
  const hookMic = () => {
    const s = txctl.get()?.micStream() ?? null;
    if (micSrc && micSrc.mediaStream === s) return;
    micSrc?.disconnect();
    micSrc = null;
    if (!s) return;
    micSrc = ctx.createMediaStreamSource(s);
    micGain ??= new GainNode(ctx, { gain: 0 });
    micSrc.connect(micGain);
    micGain.connect(dest);
  };
  if (withTx) {
    hookMic();
    unsub = useStore.subscribe((s, prev) => {
      if (s.tx?.keyed !== prev.tx?.keyed || s.tx !== prev.tx) {
        hookMic();
        micGain?.gain.setTargetAtTime(s.tx?.keyed ? 1 : 0, ctx.currentTime, 0.01);
      }
    });
  }
  const rec = new MediaRecorder(dest.stream, { mimeType: mime, audioBitsPerSecond: 64_000 });
  const chunks: Blob[] = [];
  rec.ondataavailable = (e) => e.data.size && chunks.push(e.data);
  const since = Date.now();
  const label = where();
  rec.onstop = () => {
    const blob = new Blob(chunks, { type: mime });
    const durationMs = Date.now() - since;
    if (blob.size === 0) return;
    R.save({ startedMs: since, durationMs, mime, label, size: blob.size }, blob)
      .then(() => {
        notify(`Recorded ${R.duration(durationMs)}${label ? ` on ${label}` : ''} (Recordings…)`);
        useStore.setState({ recListVersion: useStore.getState().recListVersion + 1 });
      })
      .catch((e: Error) => notify(`The recording couldn’t be kept: ${e.message}`));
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
      micSrc?.disconnect();
      micGain?.disconnect();
    },
  };
  useStore.setState({ recording: { since, withTx } });
  return null;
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
