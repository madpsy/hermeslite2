// Recording: the button (with its time running) and the recordings kept, played here, saved as files or deleted.

import * as P from '../engine/prefs';
import { type CSSProperties, useEffect, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as R from '../engine/recorder';
import * as rec from './recctl';
import * as airplay from '../engine/airplay';
import { frameTap } from '../engine/mic';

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
      <button className="btn" title="The transcripts saved on the server (from a Transcribe window)" onClick={() => set({ transcriptsOpen: true })}>
        Transcripts…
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
  const [playing, setPlaying] = useState<{ id: number; url: string; rec: R.Rec; fromS: number } | null>(null);
  const [withTx, setWithTx] = useState(() => P.get('recTx'));
  const [auto, setAuto] = useState(() => P.get('recAuto'));
  const [qsoOnly, setQsoOnly] = useState(() => P.get('recQsoOnly'));
  const [find, setFind] = useState('');
  const ask = useStore((s) => s.recPlay);
  const [idle, setIdle] = useState(() => P.get('recIdleS'));
  // Playing transmits (off each time the window opens: the transmitter isn't keyed by surprise).
  const [air, setAir] = useState(false);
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
  // (asked for from the log: played as soon as the list is in)
  useEffect(() => {
    if (!ask || !list) return;
    set({ recPlay: null });
    const r = list.find((x) => x.id === ask.id);
    if (r) void play(r, ask.fromS);
    else setErr('That recording has been deleted');
  }, [ask, list]);
  const play = async (r: R.Rec, fromS = 0) => {
    const b = await R.audio(r.id).catch((e: Error) => (setErr(e.message), null));
    if (!b) return setErr('That recording’s audio is missing');
    setPlaying({ id: r.id, url: URL.createObjectURL(b), rec: r, fromS });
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
  const wanted = find.trim().toUpperCase();
  const shown = (list ?? []).filter((r) => !wanted || r.label.toUpperCase().includes(wanted) || r.qsos?.some((q) => q.call.includes(wanted)));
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
            <button
              className={`btn ${auto ? 'on' : ''}`}
              aria-pressed={auto}
              title="Start recording as the transmitter is keyed (a QSO's first over), and stop any recording when nothing has been keyed for the idle time"
              onClick={() => {
                P.put('recAuto', !auto);
                setAuto(!auto);
              }}
            >
              Record when I transmit
            </button>
            {auto && (
              <button
                className={`btn ${qsoOnly ? 'on' : ''}`}
                aria-pressed={qsoOnly}
                title={`Keep a recording that started on its own only if a QSO was logged in it (or within ${R.LATE_MS / 60_000} minutes of its end)`}
                onClick={() => {
                  P.put('recQsoOnly', !qsoOnly);
                  setQsoOnly(!qsoOnly);
                }}
              >
                Keep only QSOs
              </button>
            )}
            <label className="recs-idle" title="A recording stops this long after the last over ends (10 s to an hour), whether started by hand or by transmitting">
              Stop after
              <input
                type="number"
                min={R.IDLE_MIN_S}
                max={R.IDLE_MAX_S}
                value={idle}
                aria-label="Seconds idle before a recording stops"
                onChange={(e) => {
                  const v = R.idleS(Number(e.target.value));
                  P.put('recIdleS', v);
                  setIdle(v);
                }}
              />
              s idle
            </label>
            <button
              className={`btn recs-airbtn ${air ? 'on' : ''}`}
              aria-pressed={air}
              title="Play on the air: ▶ transmits the recording on this session's transmitter, in place of the mic (through the TX chain, as speech is), and not through the speaker. Pause, stop, the end or closing this window let go; it won't start while anything else transmits, and stops if anything else keys."
              onClick={() => {
                setPlaying(null);
                setAir(!air);
              }}
            >
              Transmit playback
            </button>
            <span className="dim recs-about">
              What the speaker plays is recorded (Opus, 64 kb/s: about 30 MB an hour), up to 4 hours at a time.
              <br />
              Transmit playback: ▶ sends a recording on the air instead of the speaker, until paused or stopped (never over another transmission).
            </span>
          </div>
          {err && <p className="devs-note warn-text">{err}</p>}
          {playing && <Player key={`${playing.id}${air ? ':air' : ''}`} url={playing.url} rec={playing.rec} fromS={playing.fromS} output={output} air={air} onClose={() => setPlaying(null)} />}
          {list && list.length === 0 ? (
            <p className="picker-empty">No recordings yet: Rec (status bar) starts one.</p>
          ) : (
            <>
            {list && (list.length > 8 || find) && (
              <input className="recs-find" value={find} placeholder="Find a call, a frequency" aria-label="Find a recording" spellCheck={false} onChange={(e) => setFind(e.target.value)} />
            )}
            {wanted && shown.length === 0 && <p className="picker-empty">No recording with “{find.trim()}”.</p>}
            <ul className="ctls-list" aria-label="Recordings, newest first">
              {shown.map((r) => (
                <li key={r.id} className={`ctls-row ${playing?.id === r.id ? 'playing' : ''}`}>
                  <span className="ctls-name">
                    {new Date(r.startedMs).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })}
                    {r.label ? ` · ${r.label}` : ''}
                    {/* (a call: from where its QSO is) */}
                    {r.qsos?.map((q, i) => (
                      <button key={i} className="btn recs-call" title={`Play the QSO with ${q.call}`} onClick={() => void play(r, R.forQso([r], { call: q.call, atMs: q.qsoMs })?.fromS)}>
                        {q.call}
                      </button>
                    ))}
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
            </>
          )}
        </div>
      </section>
    </div>
  );
}

/** A recording playing: play/pause, its position (drag, click or the arrow keys to seek), the time, stop. Its length is
 * the recording's own until the audio's is known (R.audio writes it into a browser's WebM, which has none).
 *
 * On the air (`air`): its audio goes to the transmitter in place of the mic (engine/airplay: the transmit panel keys
 * for it, refusing while anything else transmits) and not to the speaker. Playing keys; pausing, the end, stop and
 * closing the window let go, as does anything else keying (the panel stops it). */
function Player({ url, rec, fromS, output, air, onClose }: { url: string; rec: R.Rec; fromS: number; output: string; air: boolean; onClose: () => void }) {
  const audio = useRef<HTMLAudioElement>(null);
  const [paused, setPaused] = useState(true);
  const [onAir, setOnAir] = useState(false);
  const [at, setAt] = useState(fromS);
  const [len, setLen] = useState(rec.durationMs / 1000);
  // (dragging: the bar follows the hand, not the audio)
  const dragging = useRef(false);
  // On the air: the audio's way to the transmitter, whether keyed (frames sent only then), when last let go.
  const tap = useRef<{ ctx: AudioContext; node: AudioWorkletNode } | null>(null);
  const keyed = useRef(false);
  const releasedAt = useRef(0);
  const unkey = () => {
    if (!keyed.current) return;
    keyed.current = false;
    releasedAt.current = performance.now();
    setOnAir(false);
    airplay.get()?.key(false);
  };
  // (played where the receivers play)
  useEffect(() => {
    const a = audio.current as (HTMLAudioElement & { setSinkId?: (id: string) => Promise<void> }) | null;
    if (!air && a?.setSinkId && output) void a.setSinkId(output).catch(() => undefined);
  }, [output, air]);
  // The position, smoothly while playing.
  useEffect(() => {
    if (paused) return;
    let raf = 0;
    const tick = () => {
      const a = audio.current;
      if (a && !dragging.current) setAt(a.currentTime);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [paused]);
  // On the air: the audio to the transmitter (not the speaker); told to stop by the panel; let go when it goes.
  useEffect(() => {
    if (!air) {
      void audio.current?.play().catch(() => undefined);
      return;
    }
    let gone = false;
    void start();
    return () => {
      gone = true;
      airplay.playing(null);
      unkey();
      const t = tap.current;
      tap.current = null;
      void t?.ctx.close().catch(() => undefined);
    };
    async function start() {
      const a = audio.current;
      if (!a) return;
      const ctx = new AudioContext({ sampleRate: 48_000, latencyHint: 'interactive' });
      try {
        const node = await frameTap(ctx, (f) => keyed.current && airplay.get()?.inject(f));
        if (gone) return void ctx.close();
        ctx.createMediaElementSource(a).connect(node);
        await ctx.resume();
        tap.current = { ctx, node };
      } catch (e) {
        void ctx.close();
        notify(`Can’t send the recording: ${(e as Error).message}`);
        return onClose();
      }
      await playAir();
    }
  }, []);

  /** On the air: key (if nothing else transmits), then play just after (the transmitter on first). */
  const playAir = async () => {
    const a = audio.current;
    if (!a || !tap.current) return;
    let why = airplay.why();
    // (just let go: the server's word that the transmitter is off may still be on its way)
    while (why && performance.now() - releasedAt.current < 2000) {
      await new Promise((r) => setTimeout(r, 100));
      why = airplay.why();
    }
    if (why) {
      notify(why);
      return;
    }
    keyed.current = true;
    setOnAir(true);
    // (the panel stops it when anything else keys, the radio goes, or the panel does)
    airplay.playing(() => {
      unkey();
      audio.current?.pause();
    });
    airplay.get()?.key(true);
    await new Promise((r) => setTimeout(r, 80));
    if (!keyed.current) return;
    await a.play().catch((e: Error) => {
      unkey();
      notify(`Can’t play the recording: ${e.message}`);
    });
  };
  const seek = (t: number) => {
    const a = audio.current;
    setAt(t);
    if (a) a.currentTime = Math.min(Math.max(0, t), len || 0);
  };
  const toggle = () => {
    const a = audio.current;
    if (!a) return;
    if (!a.paused) {
      unkey();
      a.pause();
    } else if (air) void playAir();
    else void a.play().catch(() => undefined);
  };
  const name = new Date(rec.startedMs).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
  return (
    <div className={`recs-player ${onAir ? 'air' : ''}`} role="group" aria-label={`Playing the recording of ${name}${air ? ' on the air' : ''}`}>
      <audio
        ref={audio}
        src={url}
        onPlay={() => setPaused(false)}
        onPause={() => {
          setPaused(true);
          unkey();
        }}
        onEnded={(e) => {
          // (played through: the transmitter let go, back to the start, ready to play again)
          unkey();
          e.currentTarget.currentTime = 0;
          setAt(0);
        }}
        onTimeUpdate={(e) => !dragging.current && setAt(e.currentTarget.currentTime)}
        onLoadedMetadata={(e) => {
          if (fromS > 0) e.currentTarget.currentTime = fromS;
        }}
        onDurationChange={(e) => {
          const d = e.currentTarget.duration;
          if (Number.isFinite(d) && d > 0) setLen(d);
        }}
      />
      <button
        className="btn recs-pp"
        aria-label={paused ? (air ? 'Transmit' : 'Play') : 'Pause'}
        title={paused ? (air ? 'Transmit it (space)' : 'Play (space)') : air ? 'Pause: the transmitter lets go (space)' : 'Pause (space)'}
        onClick={toggle}
      >
        {paused ? '▶' : '❚❚'}
      </button>
      {onAir && <span className="recs-onair">ON AIR</span>}
      <span className="recs-name" title={rec.label || name}>
        {name}
        {rec.label ? ` · ${rec.label}` : ''}
      </span>
      <input
        type="range"
        className="recs-seek"
        aria-label="Position"
        aria-valuetext={`${R.clock(at)} of ${R.clock(len)}`}
        min={0}
        max={Math.max(len, 0.001)}
        step={0.1}
        value={Math.min(at, len)}
        style={{ '--p': `${len > 0 ? (Math.min(at, len) / len) * 100 : 0}%` } as CSSProperties}
        onPointerDown={() => (dragging.current = true)}
        onPointerUp={() => (dragging.current = false)}
        onPointerCancel={() => (dragging.current = false)}
        onChange={(e) => seek(Number(e.currentTarget.value))}
        onKeyDown={(e) => {
          // (5 s a step, a minute with Page Up/Down; space plays and pauses)
          const step = e.key === 'ArrowRight' || e.key === 'ArrowUp' ? 5 : e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? -5 : e.key === 'PageUp' ? 60 : e.key === 'PageDown' ? -60 : 0;
          if (step) {
            e.preventDefault();
            seek(at + step);
          } else if (e.key === ' ') {
            e.preventDefault();
            toggle();
          }
        }}
      />
      <span className="recs-time">
        {R.clock(at)} / {R.clock(len)}
      </span>
      <button className="btn" aria-label="Stop" title={air ? 'Stop (the transmitter lets go)' : 'Stop'} onClick={onClose}>
        ■
      </button>
    </div>
  );
}
