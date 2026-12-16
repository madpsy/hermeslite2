import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import * as K from "../engine/voicekeyer";
import * as P from "../engine/prefs";
import * as ticker from "../engine/ticker";
import type { Mic } from "../engine/mic";
import { notify } from "../store";
import { Num, Toggle } from "./controls";
import * as fnreg from "./fnreg";

export interface KeyerCtl {
  /** Stop playing (and any repeat). */
  stop: () => void;
}

interface Props {
  mic: () => Mic | undefined;
  micOn: boolean;
  /** Transmitting is allowed now (a radio that can, not refused, not CW). */
  can: boolean;
  open: boolean;
  /** Where the panel goes (below the transmit row). */
  panelEl: HTMLElement | null;
  /** The keyer wants the transmitter on (true) or off. */
  onKey: (on: boolean) => void;
  ctl: React.MutableRefObject<KeyerCtl | null>;
}

/** The message buttons (one per recorded slot) and, when open, the panel to record, import, name and clear. */
export function VoiceKeyer({
  mic,
  micOn,
  can,
  open,
  panelEl,
  onKey,
  ctl,
}: Props) {
  const [msgs, setMsgs] = useState<Record<number, K.Message>>({});
  const [playing, setPlaying] = useState<{
    slot: number;
    phase: "play" | "gap";
  } | null>(null);
  const [recording, setRecording] = useState<number | null>(null);
  const [opts, setOptsState] = useState(() => P.get('voiceKeyer'));
  const player = useRef<K.Player | null>(null);
  const gapTimer = useRef<(() => void) | null>(null);
  const rec = useRef<Float32Array[]>([]);
  const optsRef = useRef(opts);
  optsRef.current = opts;
  const setOpts = (o: Partial<typeof opts>) => {
    const v = { ...opts, ...o };
    setOptsState(v);
    P.put('voiceKeyer', v);
  };

  useEffect(() => {
    K.loadAll()
      .then((l) => setMsgs(Object.fromEntries(l.map((m) => [m.slot, m]))))
      .catch(() =>
        notify("Voice keyer: this browser’s storage isn’t available"),
      );
  }, []);

  const stop = () => {
    player.current?.stop();
    player.current = null;
    gapTimer.current?.();
    gapTimer.current = null;
    setPlaying(null);
    onKey(false);
  };
  ctl.current = { stop };
  useEffect(() => () => stop(), []);
  useEffect(
    () =>
      fnreg.provide({
        ...Object.fromEntries(['vk.play.1', 'vk.play.2', 'vk.play.3', 'vk.play.4', 'vk.play.5', 'vk.play.6'].map((id, i) => [id, { run: () => fnLive.current(i + 1) }])),
        'vk.stop': { run: () => fnLive.current(null) },
      }),
    [],
  );
  // (no transmitting any more: stop)
  useEffect(() => {
    if (!can && playing) stop();
  }, [can]);

  const play = (slot: number) => {
    const m = msgs[slot];
    const mc = mic();
    if (!m || !mc) return;
    const fr = K.frames(m.pcm);
    const once = () => {
      setPlaying({ slot, phase: "play" });
      onKey(true);
      const p = new K.Player(
        fr,
        (f) => mc.inject(f),
        () => {
          onKey(false);
          if (optsRef.current.repeat) {
            setPlaying({ slot, phase: "gap" });
            gapTimer.current = ticker.after(optsRef.current.gapS * 1000, once);
          } else {
            player.current = null;
            setPlaying(null);
          }
        },
      );
      player.current = p;
      p.start();
    };
    once();
  };

  const record = (slot: number) => {
    const mc = mic();
    if (recording !== null) {
      // Stop: trimmed and kept.
      if (mc) mc.onCapture = null;
      const n = rec.current.reduce((a, f) => a + f.length, 0);
      const all = new Float32Array(n);
      let o = 0;
      for (const f of rec.current) {
        all.set(f, o);
        o += f.length;
      }
      rec.current = [];
      const s = recording;
      setRecording(null);
      const pcm = K.trim(all);
      if (!pcm.length) {
        notify("Nothing recorded: the mic stayed quiet");
        return;
      }
      void save({ slot: s, name: msgs[s]?.name ?? `Message ${s}`, pcm });
      return;
    }
    if (!mc || !micOn) {
      notify("Turn the mic on to record");
      return;
    }
    rec.current = [];
    setRecording(slot);
    mc.onCapture = (x) => {
      rec.current.push(x.slice());
      // (through the latest render's record: this closure's still thinks nothing is recording)
      if (rec.current.length * K.FRAME >= K.MAX_S * K.RATE) recordRef.current(slot);
    };
  };
  const recordRef = useRef(record);
  recordRef.current = record;

  const save = async (m: K.Message) => {
    try {
      await K.store(m);
      setMsgs((x) => ({ ...x, [m.slot]: m }));
    } catch {
      notify("Couldn’t keep the message: storage refused");
    }
  };

  const importFile = async (slot: number, f: File) => {
    try {
      const pcm = await K.decode(await f.arrayBuffer());
      await save({
        slot,
        name: f.name.replace(/\.[^.]+$/, "").slice(0, 30) || `Message ${slot}`,
        pcm,
      });
      notify(`Message ${slot}: ${K.fmtLen(pcm)} imported`);
    } catch {
      notify("Couldn’t read that file as audio");
    }
  };

  const slots = Array.from({ length: K.SLOTS }, (_, i) => i + 1);
  const busy = recording !== null;
  // A controller's or a shortcut's message buttons (ui/fnreg.ts): as these buttons, the latest through a ref.
  const fnLive = useRef<(s: number | null) => void>(() => {});
  fnLive.current = (s) => {
    if (s === null) return stop();
    const m = msgs[s];
    if (!m) return notify(`Voice message ${s}: empty`);
    if (busy) return notify("The voice keyer is recording");
    if (!can) return notify("The voice keyer can’t transmit now");
    if (playing?.slot === s) return stop();
    stop();
    play(s);
  };

  const btn = (s: number) => {
    const m = msgs[s];
    const on = playing?.slot === s;
    return (
      <button
        key={s}
        className={`btn vk-play ${on ? "on" : ""} ${on && playing?.phase === "play" ? "keyed" : ""}`}
        aria-pressed={on}
        disabled={!m || busy || (!can && !on)}
        title={
          !m
            ? `Message ${s}: empty`
            : on
              ? playing?.phase === "gap"
                ? `Waiting ${opts.gapS} s to send “${m.name}” again: click to stop`
                : `Sending “${m.name}”: click to stop`
              : `Send “${m.name}” (${K.fmtLen(m.pcm)})${opts.repeat ? `, again every ${opts.gapS} s` : ""}`
        }
        onClick={() => (on ? stop() : (stop(), play(s)))}
      >
        {on ? (playing?.phase === "gap" ? "⏸" : "■") : "▶"} {s}
      </button>
    );
  };

  return (
    <>
      {slots.some((s) => msgs[s]) && (
        <span className="vk-row" role="group" aria-label="Voice keyer">
          {slots.filter((s) => msgs[s]).map(btn)}
        </span>
      )}
      {open &&
        panelEl &&
        createPortal(
          <div
            className="vk-panel"
            role="group"
            aria-label="Voice keyer messages"
          >
            <div className="vk-opts">
              <Toggle
                on={opts.repeat}
                label="Repeat"
                title="Send again after the gap, until stopped (a CQ loop)"
                onChange={(v) => setOpts({ repeat: v })}
              />
              <Num
                label="Gap"
                value={opts.gapS}
                min={1}
                max={60}
                step={1}
                unit="s"
                title="Listening time between repeats"
                onChange={(v) => setOpts({ gapS: v })}
              />
            </div>
            {slots.map((s) => {
              const m = msgs[s];
              return (
                <div className="vk-slot" key={s}>
                  {btn(s)}
                  <input
                    className="numin vk-name"
                    value={m?.name ?? ""}
                    placeholder={`Message ${s}`}
                    maxLength={30}
                    disabled={!m}
                    aria-label={`Message ${s} name`}
                    onChange={(e) =>
                      m && void save({ ...m, name: e.target.value })
                    }
                  />
                  <span className="st-v dim vk-len">
                    {m ? K.fmtLen(m.pcm) : "—"}
                  </span>
                  <button
                    className={`btn ${recording === s ? "on keyed" : ""}`}
                    disabled={(busy && recording !== s) || playing !== null}
                    title={
                      recording === s
                        ? "Stop recording (silence at the ends is trimmed)"
                        : `Record message ${s} from the mic (up to ${K.MAX_S} s)`
                    }
                    onClick={() => record(s)}
                  >
                    {recording === s ? "■ Stop" : "● Rec"}
                  </button>
                  <label
                    className={`btn ${busy || playing !== null ? "disabled" : ""}`}
                    title="Import an audio file (WAV, MP3, Ogg…): mono, 48 kHz, peak −6 dBFS, up to 30 s"
                  >
                    Import
                    <input
                      type="file"
                      accept="audio/*"
                      hidden
                      disabled={busy || playing !== null}
                      onChange={(e) => {
                        const f = e.target.files?.[0];
                        e.target.value = "";
                        if (f) void importFile(s, f);
                      }}
                    />
                  </label>
                  <button
                    className="btn"
                    disabled={!m}
                    title="Download as a WAV file"
                    onClick={() => {
                      if (!m) return;
                      const url = URL.createObjectURL(K.wav(m.pcm));
                      const a = document.createElement("a");
                      a.href = url;
                      a.download = `${m.name || `message-${s}`}.wav`;
                      a.click();
                      setTimeout(() => URL.revokeObjectURL(url), 1000);
                    }}
                  >
                    WAV
                  </button>
                  <button
                    className="btn"
                    disabled={!m || playing?.slot === s}
                    aria-label={`Clear message ${s}`}
                    title="Clear"
                    onClick={() => {
                      K.erase(s).catch(() => notify("Couldn’t clear the message: storage refused"));
                      setMsgs((x) => {
                        const y = { ...x };
                        delete y[s];
                        return y;
                      });
                    }}
                  >
                    ✕
                  </button>
                </div>
              );
            })}
            {!micOn && (
              <div className="st-l dim">
                Recording needs the mic on; imports and sending don’t.
              </div>
            )}
          </div>,
          panelEl,
        )}
    </>
  );
}
