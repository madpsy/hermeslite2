// Recording: the button (with its time running) and the recordings kept, played here, saved as files or deleted.

import * as P from '../engine/prefs';
import { useEffect, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as R from '../engine/recorder';
import * as rec from './recctl';

export function RecButton() {
  const r = useStore((s) => s.recording);
  const set = useStore((s) => s.set);
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!r) return;
    const iv = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(iv);
  }, [r]);
  const withTx = P.get('recTx');
  return (
    <span className="recs-ctl">
      <button
        className={`btn recbtn ${r ? 'on' : ''}`}
        aria-pressed={!!r}
        title={r ? 'Stop recording (it is kept: Recordings…)' : `Record what the speaker plays${withTx ? ', and your transmissions' : ''}`}
        onClick={() => {
          if (r) rec.stop();
          else {
            const why = rec.start(withTx);
            if (why) notify(why);
          }
        }}
      >
        <span className="rec-dot" aria-hidden="true" />
        {r ? R.duration(now - r.since) : 'Rec'}
      </button>
      <button className="btn" title="The recordings kept in this browser" onClick={() => set({ recOpen: true })}>
        Recordings…
      </button>
    </span>
  );
}

export function RecordingsDialog() {
  const open = useStore((s) => s.recOpen);
  if (!open) return null;
  return <Dialog />;
}

function Dialog() {
  const set = useStore((s) => s.set);
  const version = useStore((s) => s.recListVersion);
  const output = useStore((s) => s.devices.output);
  const [list, setList] = useState<R.Rec[] | null>(null);
  const [err, setErr] = useState('');
  const [playing, setPlaying] = useState<{ id: number; url: string } | null>(null);
  const [withTx, setWithTx] = useState(() => P.get('recTx'));
  const audio = useRef<HTMLAudioElement>(null);
  useEffect(() => {
    R.list()
      .then(setList)
      .catch((e: Error) => setErr(e.message));
  }, [version]);
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ recOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [set]);
  useEffect(
    () => () => {
      if (playing) URL.revokeObjectURL(playing.url);
    },
    [playing],
  );
  // (played where the receivers play)
  useEffect(() => {
    const a = audio.current as (HTMLAudioElement & { setSinkId?: (id: string) => Promise<void> }) | null;
    if (a?.setSinkId && output) void a.setSinkId(output).catch(() => undefined);
  }, [playing, output]);

  const play = async (r: R.Rec) => {
    const b = await R.audio(r.id).catch((e: Error) => (setErr(e.message), null));
    if (!b) return setErr('That recording’s audio is missing');
    setPlaying({ id: r.id, url: URL.createObjectURL(b) });
  };
  const download = async (r: R.Rec) => {
    const b = await R.audio(r.id).catch((e: Error) => (setErr(e.message), null));
    if (!b) return setErr('That recording’s audio is missing');
    const a = document.createElement('a');
    a.href = URL.createObjectURL(b);
    a.download = R.fileName(r);
    a.click();
    window.setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
  };
  const del = async (r: R.Rec) => {
    if (playing?.id === r.id) setPlaying(null);
    await R.remove(r.id).catch((e: Error) => setErr(e.message));
    useStore.setState({ recListVersion: useStore.getState().recListVersion + 1 });
  };
  const total = (list ?? []).reduce((a, r) => a + r.size, 0);

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ recOpen: false })}>
      <section className="picker recs" role="dialog" aria-label="Recordings">
        <header>
          <h2>Recordings</h2>
          <span className="dim">{list ? `${list.length} · ${R.size(total)}` : ''}</span>
          <button className="btn" aria-label="Close" onClick={() => set({ recOpen: false })}>
            ✕
          </button>
        </header>
        <div className="ctls-body">
          <div className="spots-row">
            <button
              className={`btn ${withTx ? 'on' : ''}`}
              aria-pressed={withTx}
              title="Recordings take what you transmit too (both sides of a QSO): the signal as sent to the radio, voice after the TX chain, a data mode’s tones, a program’s audio; from the next recording"
              onClick={() => {
                P.put('recTx', !withTx);
                setWithTx(!withTx);
              }}
            >
              With my transmissions
            </button>
            <span className="dim">What the speaker plays is recorded (Opus, 64 kb/s: about 30 MB an hour), up to 4 hours at a time.</span>
          </div>
          {err && <p className="devs-note warn-text">{err}</p>}
          {playing && (
            <audio
              ref={audio}
              className="recs-player"
              src={playing.url}
              controls
              autoPlay
              onEnded={() => setPlaying(null)}
              onLoadedMetadata={(e) => {
                // (a browser's own recordings may carry no length: a seek past the end makes it find it, then back)
                const a = e.currentTarget;
                if (a.duration !== Infinity) return;
                a.currentTime = 1e101;
                a.addEventListener('durationchange', () => (a.currentTime = 0), { once: true });
              }}
            />
          )}
          {list && list.length === 0 ? (
            <p className="picker-empty">No recordings yet: Rec (status bar) starts one.</p>
          ) : (
            <ul className="ctls-list" aria-label="Recordings, newest first">
              {(list ?? []).map((r) => (
                <li key={r.id} className={`ctls-row ${playing?.id === r.id ? 'playing' : ''}`}>
                  <span className="ctls-name">
                    {new Date(r.startedMs).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })}
                    {r.label ? ` · ${r.label}` : ''}
                  </span>
                  <span className="dim">{R.duration(r.durationMs)}</span>
                  <span className="dim">{R.size(r.size)}</span>
                  <button className="btn" aria-label={`Play the recording of ${new Date(r.startedMs).toLocaleString()}`} onClick={() => void play(r)}>
                    ▶
                  </button>
                  <button className="btn" aria-label="Save as a file" title={R.fileName(r)} onClick={() => void download(r)}>
                    ⬇
                  </button>
                  <button className="btn" aria-label="Delete" onClick={() => void del(r)}>
                    ✕
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      </section>
    </div>
  );
}
