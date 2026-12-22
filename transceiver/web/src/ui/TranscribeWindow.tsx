// A transcription's window (rendered into its pop-out by App): the receiver (its letter, dial, mode and filter), Start
// and Stop; the language spoken, the model, what's shown; how it's going; and the transcript, a line settling after
// another, the one being spoken rewritten as it's heard. The layout and the wording follow the receiver project's speech-to-text.
// The recogniser runs in the main window (engine/transcribe/), so it goes on with this window closed.

import { entitle } from '../engine/windows';
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import { useStation } from '../engine/station';
import { allSegments, formatSince, LINE_LIMITS, saveFilename, toText, VIEWS, visibleSegments, type View } from '../engine/transcribe/frames';
import { describeError, downloadPercent, modelLabel, spokenName, VOICE_MODES } from '../engine/transcribe/local';
import { models } from '../engine/transcribe/models';
import * as runs from '../engine/transcribe/runs';
import * as settings from '../engine/transcribe/settings';
import { RATE, voiceGroups } from '../engine/transcribe/speech';
import * as speaker from '../engine/transcribe/speaker';
import { IDLE, type Transcriber } from '../engine/transcribe/transcriber';
import { RxTuning } from './PopoutBar';
import * as sttwin from './sttwin';
import { copyText, downloadText, Lines, TranscriptsDialog } from './Transcripts';

const FONT = { min: 8, max: 32, step: 2 };

const noSub = () => () => {};
const noGet = () => IDLE;

function useRun(rx: number): Transcriber | undefined {
  const [, tick] = useState(0);
  useEffect(() => runs.onChange(() => tick((n) => n + 1)), []);
  return runs.of(rx);
}

export function TranscribeWindow({ rx }: { rx: number }) {
  const spec = useStore((s) => s.transcribe[rx]);
  const receivers = useStore((s) => s.receivers);
  const r = receivers[rx];
  const run = useRun(rx);
  const st = useSyncExternalStore(run?.subscribe ?? noSub, run?.get ?? noGet);
  const ms = useSyncExternalStore(models.subscribe, models.get);
  const o = settings.useStt();
  const call = useStation().call;
  const rootRef = useRef<HTMLDivElement>(null);
  const [copied, setCopied] = useState(false);
  const [, setNow] = useState(0);
  const [saving, setSaving] = useState<{ busy: boolean; err: string }>({ busy: false, err: '' });
  const [browse, setBrowse] = useState(false);
  const canTx = useStore((s) => s.tx !== null);
  const txHere = useStore(() => sttwin.transmitsOn(rx));
  const [voices, setVoices] = useState(speaker.voices);

  useEffect(() => speaker.onVoices(() => setVoices(speaker.voices())), []);
  // (which models the server has: asked as the window opens, and again when a run starts)
  useEffect(() => void models.refresh().catch(() => {}), [st.status]);
  // ("last heard" counts up by itself)
  useEffect(() => {
    if (!st.on || st.lastAt === null) return;
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, [st.on, st.lastAt]);

  const L = r ? V.letter(Object.keys(receivers).map(Number), rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const mode = r ? sttwin.modeOf(rx) : '';
  const radio = useRadioName();
  useEffect(() => {
    const doc = rootRef.current?.ownerDocument;
    entitle(doc, `Transcription · ${L} ${(dial / 1e3).toFixed(1)} kHz · ${radio}`);
  }, [L, dial, radio]);

  const lines = useMemo(() => visibleSegments(st.transcript, o.view, o.limit), [st.transcript, o.view, o.limit]);
  const groups = useMemo(() => voiceGroups(voices), [voices]);
  if (!spec) return <div className="decwin" ref={rootRef} />;

  const everything = allSegments(st.transcript);
  const job = st.on && st.status === 'starting' ? ms.job : null;
  const copy = () =>
    void copyText(rootRef.current, toText(everything, o.timestamps)).then(
      () => {
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      },
      () => {},
    );
  const download = () => {
    const last = everything.at(-1)?.at ?? Date.now();
    downloadText(rootRef.current, saveFilename({ callsign: call, frequency: dial, mode, from: everything[0]?.at ?? last, to: last }), toText(everything, o.timestamps));
  };
  const save = () => {
    setSaving({ busy: true, err: '' });
    void run?.save({ call, radio, freq_hz: dial, mode }).then(
      () => setSaving({ busy: false, err: '' }),
      (e: Error) => setSaving({ busy: false, err: `Couldn’t save it on the server: ${e.message}` }),
    );
  };
  // (kept, and nothing settled since)
  const kept = st.saved !== null && st.saved.lines === st.transcript.done.length && !st.transcript.live && !st.transcript.liveTx;

  let status: string;
  if (!st.on) status = 'Stopped';
  else if (st.status === 'running') status = 'Listening';
  else if (job) status = `Downloading the speech model to the server: ${downloadPercent(job)}% (once; after this no internet is needed)`;
  else if (st.loading) status = `Loading the speech model: ${downloadPercent(st.loading)}%`;
  else status = 'Starting…';

  let empty = 'Tune to a voice transmission and press Start.';
  if (o.view === 'live' && st.transcript.done.length) empty = 'Nothing being said at the moment.';
  else if (st.on) empty = st.status === 'running' ? 'Listening: nothing transcribed yet.' : 'Starting the speech recogniser…';

  const langs = st.languages ?? (st.lang ? [st.lang] : []);
  const setLang = (lang: string) => {
    settings.set({ lang });
    sttwin.update(rx, (s) => ({ ...s, lang }));
  };
  const font = (d: number) => settings.set({ font: Math.max(FONT.min, Math.min(FONT.max, o.font + d)) });
  const canSpeak = speaker.supported();

  return (
    <div className="decwin sttwin" ref={rootRef}>
      <div className="decbar" role="group" aria-label={`Transcription of ${L}`}>
        <span className="popbar-id on" title={`Transcribing receiver ${L}`}>
          {L}
        </span>
        <RxTuning rx={rx} />
        {spec.on ? (
          <button className="btn dec-stop" title={`Stop transcribing ${L}; the text stays`} onClick={() => sttwin.update(rx, (s) => ({ ...s, on: false }))}>
            Stop
          </button>
        ) : (
          <button className="btn primary dec-stop" title={`Transcribe receiver ${L}`} onClick={() => sttwin.update(rx, (s) => ({ ...s, on: true }))}>
            Start
          </button>
        )}
      </div>
      <div className="decbar stt-set">
        <label className="dec-check" title="The language being spoken on the air. Changing it starts the recogniser again">
          Spoken
          <select value={st.lang} disabled={!langs.length} onChange={(e) => setLang(e.target.value)}>
            {langs.map((l) => (
              <option key={l} value={l}>
                {spokenName(l)}
              </option>
            ))}
          </select>
        </label>
        <label className="dec-check" title={spec.on ? 'Stop transcribing to change the model' : 'Base is the more accurate; Tiny keeps up on a slower computer. Each is downloaded to the server the first time it’s used, and kept there'}>
          Model
          <select value={o.model} disabled={spec.on} onChange={(e) => settings.set({ model: e.target.value === 'tiny' ? 'tiny' : 'base' })}>
            {ms.models.length ? (
              ms.models.map((m) => (
                <option key={m.id} value={m.id}>
                  {modelLabel(m)}
                </option>
              ))
            ) : (
              <option value={o.model}>{o.model === 'tiny' ? 'Tiny' : 'Base'}</option>
            )}
          </select>
        </label>
        <span className="seg" role="radiogroup" aria-label="Lines shown">
          {VIEWS.map((v: { value: View; label: string; title: string }) => (
            <button key={v.value} role="radio" aria-checked={o.view === v.value} className={o.view === v.value ? 'on' : ''} title={v.title} onClick={() => settings.set({ view: v.value })}>
              {v.label}
            </button>
          ))}
        </span>
        <label className="dec-check" title="How many settled lines to keep on screen. Everything is still copied and saved">
          Show
          <select value={o.limit} onChange={(e) => settings.set({ limit: Number(e.target.value) })}>
            {LINE_LIMITS.map((l) => (
              <option key={l.value} value={l.value}>
                {l.label}
              </option>
            ))}
          </select>
        </label>
        <span className="seg" role="group" aria-label="Text size">
          <button title="Smaller text" aria-label="Smaller text" disabled={o.font <= FONT.min} onClick={() => font(-FONT.step)}>
            A−
          </button>
          <button title="Larger text" aria-label="Larger text" disabled={o.font >= FONT.max} onClick={() => font(FONT.step)}>
            A+
          </button>
        </span>
      </div>
      <div className="dec-status" role="status">
        <span>{status}</span>
        {job && (
          <>
            <span className="dec-prog">
              <div style={{ width: `${downloadPercent(job)}%` }} />
            </span>
            <button
              className="btn"
              title="Stop the download"
              onClick={() => {
                sttwin.update(rx, (s) => ({ ...s, on: false }));
                void models.cancel();
              }}
            >
              Cancel
            </button>
          </>
        )}
        {st.on && st.lastAt !== null && (
          <span className="dec-count" title="How long since anything was transcribed: nothing is written while nobody speaks, so this is the sign it’s still running">
            Last heard {formatSince(Date.now() - st.lastAt)} ago
          </span>
        )}
      </div>
      {mode && !VOICE_MODES.includes(mode) && st.on && <div className="dec-warn">{mode} carries no speech: anything transcribed will be invented out of the noise.</div>}
      {st.failure && <div className="dec-warn">{st.failure}</div>}
      {st.on && st.note && <div className="dec-warn">{st.note}</div>}
      {st.on && st.txFailure && <div className="dec-warn">Your transmissions: {st.txFailure}</div>}
      {saving.err && <div className="dec-warn">{saving.err}</div>}
      {st.on && st.silent && <div className="dec-warn">{describeError('silent').message}</div>}
      <div className="dec-tools">
        <label className="dec-check" title="Show the UTC time each line was spoken">
          <input type="checkbox" checked={o.timestamps} onChange={(e) => settings.set({ timestamps: e.target.checked })} />
          Times
        </label>
        <label className="dec-check" title="Keep the newest line in view">
          <input type="checkbox" checked={o.autoScroll} onChange={(e) => settings.set({ autoScroll: e.target.checked })} />
          Auto-scroll
        </label>
        <label
          className={`dec-check ${canTx ? '' : 'dec-check-off'}`}
          title={
            canTx
              ? `Write down what you transmit as well, each of your overs on lines of its own marked TX and what’s received marked RX (voice modes; on the receiver you transmit on${txHere ? '' : ', which isn’t this one now'}). A second recogniser listens to your side, so it needs more of the computer`
              : 'This radio doesn’t transmit (receive only), so there’s nothing of yours to write down'
          }
        >
          <input type="checkbox" checked={o.tx} disabled={!canTx} onChange={(e) => settings.set({ tx: e.target.checked })} />
          Transcribe my TX
        </label>
        <label className={`dec-check ${canSpeak ? '' : 'dec-check-off'}`} title={canSpeak ? 'Read each finished line aloud, so a frequency can be left running without watching this window' : 'This browser has no speech synthesiser'}>
          <input type="checkbox" checked={o.speak} disabled={!canSpeak} onChange={(e) => settings.set({ speak: e.target.checked })} />
          Read aloud
        </label>
        <span className="dec-count" title="Finished lines (the one still being spoken isn’t counted)">
          {st.transcript.done.length} line{st.transcript.done.length === 1 ? '' : 's'}
        </span>
        <button className="btn" onClick={copy} disabled={!everything.length} title="Copy the whole transcript">
          {copied ? 'Copied' : 'Copy'}
        </button>
        <button
          className="btn"
          onClick={save}
          disabled={!everything.length || saving.busy || kept}
          title={st.saved ? 'Keep what has been added since: the saved transcript is brought up to date' : 'Keep the whole transcript on the server (Saved… shows those kept)'}
        >
          {saving.busy ? 'Saving…' : kept ? 'Saved' : st.saved ? 'Save again' : 'Save'}
        </button>
        <button className="btn" onClick={download} disabled={!everything.length} title="Download the whole transcript as a text file">
          Download
        </button>
        <button className="btn" onClick={() => run?.clear()} disabled={!everything.length}>
          Clear
        </button>
        <button className="btn" onClick={() => setBrowse(true)} title="The transcripts saved on the server">
          Saved…
        </button>
      </div>
      {o.speak && canSpeak && (
        <div className="dec-tools stt-tts">
          {voices.length === 0 ? (
            <span>This browser has no voices installed, so nothing will be read out.</span>
          ) : (
            <label className="dec-check" title="The voice that reads">
              Voice
              <select value={o.voice} onChange={(e) => settings.set({ voice: e.target.value })}>
                <option value="">Automatic</option>
                {groups.map((g) => (
                  <optgroup key={g.label} label={g.label}>
                    {g.options.map((v) => (
                      <option key={v.value} value={v.value}>
                        {v.label}
                      </option>
                    ))}
                  </optgroup>
                ))}
              </select>
            </label>
          )}
          <label className="dec-check" title="How fast it reads">
            Rate {o.rate.toFixed(1)}×
            <input type="range" min={RATE.min} max={RATE.max} step={RATE.step} value={o.rate} onChange={(e) => settings.set({ rate: Number(e.target.value) })} />
          </label>
          <label className="dec-check" title="Silence this receiver while a line is read out, so the two don’t talk over each other (its mute and level are left alone)">
            <input type="checkbox" checked={o.duck} onChange={(e) => settings.set({ duck: e.target.checked })} />
            Quieten the receiver
          </label>
          {st.speaking && <span className="stt-speaking">Reading</span>}
        </div>
      )}
      <Lines lines={lines} timestamps={o.timestamps} autoScroll={o.autoScroll} font={o.font} empty={empty} marked={(o.tx && canTx) || everything.some((l) => l.tx)} />
      {browse && <TranscriptsDialog onClose={() => setBrowse(false)} />}
    </div>
  );
}
