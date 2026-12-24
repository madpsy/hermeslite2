// "Keep files": FT8, FT4, FT2 and FST4 decodes in ALL.TXT and periods' audio as WAVs, on the server's disk, as WSJT-X keeps them
// (engine/ftfiles.ts): turned on and off, how much disk they use, and the files themselves to download. In the decoder
// window's toolbar, and in ⋯ on a phone.

import { useCallback, useEffect, useState } from 'react';
import * as F from '../engine/ftfiles';
import * as P from '../engine/prefs';
import { size } from '../engine/recorder';

const MB = 1_000_000;
const LIMITS = [200, 1_000, 5_000, 20_000];
/** Read again this often while it shows. */
const EVERY_MS = 15_000;

export function FtFiles() {
  const [cfg, setCfg] = useState(P.get('ftFiles'));
  const [st, setSt] = useState<F.Files | null>(null);
  const [err, setErr] = useState('');
  const load = useCallback(() => void F.status().then((s) => (setSt(s), setErr('')), (e: unknown) => setErr(String((e as Error)?.message ?? e))), []);
  useEffect(() => {
    load();
    const t = window.setInterval(load, EVERY_MS);
    return () => window.clearInterval(t);
  }, [load]);
  const set = (p: Partial<typeof cfg>) => {
    const c = { ...P.get('ftFiles'), ...p };
    P.put('ftFiles', c);
    setCfg(c);
  };
  const url = (path: string) => `${F.base() ?? ''}/${path}`;
  const problem = err || st?.error || (cfg.wav !== 'off' ? F.failed : '');
  const days = (cfg.mb * MB) / F.DAY_BYTES;
  return (
    <div className="ftfiles">
      {problem && (
        <p className="dec-warn" role="alert">
          {err ? `Not known now: ${err}` : `Not being kept: ${problem}`}
        </p>
      )}
      <label className="dec-check ftfiles-main">
        <input type="checkbox" checked={cfg.all} onChange={(e) => set({ all: e.target.checked })} />
        <span>
          <b>Every decode in ALL.TXT</b>
          <small>FT8, FT4, FT2 and FST4, heard and sent, in WSJT-X's format. A file a month</small>
        </span>
      </label>
      {!!st?.all.length && (
        <ul className="ftfiles-list">
          {st.all.map((f) => (
            <li key={f.name}>
              <a href={url(`all/${f.name}`)} download={f.name}>
                {f.name}
              </a>
              <span>{size(f.bytes)}</span>
            </li>
          ))}
        </ul>
      )}
      <div className="ftfiles-row">
        <b id="ftfiles-wav">Audio of each period</b>
        <div className="seg" role="radiogroup" aria-labelledby="ftfiles-wav">
          {([['off', 'None'], ['decodes', 'With decodes'], ['all', 'All']] as const).map(([v, t]) => (
            <button key={v} type="button" role="radio" aria-checked={cfg.wav === v} className={cfg.wav === v ? 'on' : ''} title="WAV files (12 kHz, 16 bits) that WSJT-X opens" onClick={() => set({ wav: v })}>
              {t}
            </button>
          ))}
        </div>
      </div>
      {(cfg.wav !== 'off' || !!st?.wav.files) && (
        <>
          <div className="ftfiles-row">
            <label>
              Keep at most{' '}
              <select value={cfg.mb} onChange={(e) => (set({ mb: Number(e.target.value) }), window.setTimeout(load, 1500))}>
                {[...new Set([...LIMITS, cfg.mb])]
                  .sort((a, b) => a - b)
                  .map((m) => (
                    <option key={m} value={m}>
                      {m < 1000 ? `${m} MB` : `${m / 1000} GB`}
                    </option>
                  ))}
              </select>
            </label>
            <small>
              Then the oldest go. All of one receiver's periods: about {days < 1 ? `${Math.round(days * 24)} hours` : `${days.toFixed(1)} days`}
            </small>
          </div>
          <div className="ftfiles-row">
            <span>{st ? `${st.wav.files} period${st.wav.files === 1 ? '' : 's'}, ${size(st.wav.bytes)} on the server's disk` : '…'}</span>
            {!!st?.wav.files && <Clear files={st.wav.files} onDone={setSt} onFail={setErr} />}
          </div>
          {!!st?.wav.last.length && (
            <ul className="ftfiles-list">
              {st.wav.last.map((f) => (
                <li key={f.path}>
                  <a href={url(`wav/${f.path}`)} download={f.path.split('/')[1]}>
                    {f.path.split('/')[1]}
                  </a>
                  <span>{f.path.split('/')[0]} kHz</span>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
      {st && (cfg.all || cfg.wav !== 'off' || st.all.length > 0 || st.wav.files > 0) && <p className="ftfiles-dir">On the server, in {st.dir}</p>}
    </div>
  );
}

/** Every period's audio removed: asked again on the button itself. */
function Clear({ files, onDone, onFail }: { files: number; onDone: (s: F.Files) => void; onFail: (e: string) => void }) {
  const [sure, setSure] = useState(false);
  if (!sure)
    return (
      <button type="button" className="btn" onClick={() => setSure(true)}>
        Delete the audio…
      </button>
    );
  return (
    <span className="ftfiles-sure">
      <button type="button" className="btn" autoFocus onClick={() => (setSure(false), void F.clearAudio().then(onDone, (e: unknown) => onFail(String((e as Error)?.message ?? e))))}>
        Delete all {files}
      </button>
      <button type="button" className="btn" onClick={() => setSure(false)}>
        Keep them
      </button>
    </span>
  );
}

/** The decoder window's dialog. */
export function FtFilesDialog({ onClose }: { onClose: () => void }) {
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && onClose()} onKeyDown={(e) => e.key === 'Escape' && (e.stopPropagation(), onClose())}>
      <section className="picker ftfiles-dlg" role="dialog" aria-label="Keep files">
        <header>
          <h2>Keep files</h2>
          <button className="btn" aria-label="Close" autoFocus onClick={onClose}>
            ×
          </button>
        </header>
        <div className="picker-section">
          <p className="dim">Decodes and audio on the server's disk, as WSJT-X keeps them.</p>
          <FtFiles />
        </div>
      </section>
    </div>
  );
}
