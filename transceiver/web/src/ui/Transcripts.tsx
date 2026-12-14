// The transcripts saved on the server: found by what was said, the frequency, mode or call; read here, copied,
// downloaded or deleted. Opened from the status bar, or over a transcription's window. And the lines of a transcript,
// as both draw them.

import { memo, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { formatClock, saveFilename, toText, type Said } from '../engine/transcribe/frames';
import { spokenName } from '../engine/transcribe/local';
import * as saved from '../engine/transcribe/saved';
import * as settings from '../engine/transcribe/settings';

export function copyText(near: Element | null, text: string): Promise<void> {
  const nav = near?.ownerDocument.defaultView?.navigator ?? navigator;
  return nav.clipboard ? nav.clipboard.writeText(text) : Promise.reject(new Error('no clipboard'));
}

export function downloadText(near: Element | null, name: string, text: string): void {
  const a = (near?.ownerDocument ?? document).createElement('a');
  a.href = URL.createObjectURL(new Blob([`${text}\n`], { type: 'text/plain' }));
  a.download = name;
  a.click();
  window.setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
}

type Shown = Said & { id: number; completed: boolean };

/** The lines. (Drawn again only as they change: what's around them does more often.) `marked`: each says whether it was
 * received or transmitted. */
export const Lines = memo(function Lines({ lines, timestamps, autoScroll, font, empty, marked }: { lines: Shown[]; timestamps: boolean; autoScroll: boolean; font: number; empty: string; marked: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (autoScroll && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [lines, autoScroll, font]);
  return (
    <div className="stt-lines" ref={box} style={{ fontSize: `${font}px` }} aria-live={autoScroll ? 'polite' : undefined}>
      {lines.length === 0 && <p className="cw-hint">{empty}</p>}
      {lines.map((s) => (
        <div key={s.id} className={`stt-line ${s.completed ? '' : 'live'} ${s.tx ? 'tx' : ''}`}>
          {timestamps && <span className="stt-at">{formatClock(s.at)}</span>}
          {marked && (
            <span className="stt-who" title={s.tx ? 'Transmitted' : 'Received'}>
              {s.tx ? 'TX' : 'RX'}
            </span>
          )}
          <span className="stt-text">{s.text}</span>
        </div>
      ))}
    </div>
  );
});

const when = (ms: number) => `${new Date(ms).toISOString().slice(0, 16).replace('T', ' ')} UTC`;
const span = (t: saved.Info) => {
  const m = Math.round((t.to_ms - t.from_ms) / 60_000);
  return m < 1 ? 'under a minute' : m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${m % 60} min`;
};
const where = (t: saved.Info) => `${(t.freq_hz / 1e6).toFixed(4)} MHz ${t.mode}`;

export function TranscriptsDialog({ onClose }: { onClose: () => void }) {
  const o = settings.useStt();
  const ref = useRef<HTMLDivElement>(null);
  const [search, setSearch] = useState('');
  const [page, setPage] = useState<saved.Page | null>(null);
  const [offset, setOffset] = useState(0);
  const [version, setVersion] = useState(0);
  const [one, setOne] = useState<saved.Saved | null>(null);
  const [err, setErr] = useState('');
  /** The one whose Delete was clicked once (a second does it). */
  const [sure, setSure] = useState<number | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    let gone = false;
    // (a moment after the last letter typed)
    const t = setTimeout(
      () =>
        void saved.list(search, offset).then(
          (p) => {
            if (gone) return;
            setPage(p);
            setErr('');
            // (the last of a page deleted: the page before)
            if (!p.rows.length && offset > 0) setOffset(Math.max(0, offset - saved.PAGE));
          },
          (e: Error) => !gone && setErr(e.message),
        ),
      search ? 200 : 0,
    );
    return () => {
      gone = true;
      clearTimeout(t);
    };
  }, [search, offset, version]);
  useEffect(() => {
    const win = ref.current?.ownerDocument.defaultView ?? window;
    const esc = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (one) setOne(null);
      else onClose();
    };
    win.addEventListener('keydown', esc);
    return () => win.removeEventListener('keydown', esc);
  }, [one, onClose]);

  const read = (id: number, then: (t: saved.Saved) => void) =>
    void saved.get(id).then(
      (t) => {
        setErr('');
        then(t);
      },
      (e: Error) => setErr(e.message),
    );
  const download = (t: saved.Saved) => downloadText(ref.current, saveFilename({ callsign: t.call, frequency: t.freq_hz, mode: t.mode, from: t.from_ms, to: t.to_ms }), toText(t.lines, o.timestamps));
  const copy = (t: saved.Saved) =>
    void copyText(ref.current, toText(t.lines, o.timestamps)).then(
      () => {
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      },
      () => setErr('The browser didn’t let it be copied'),
    );
  const del = (id: number) => {
    if (sure !== id) return setSure(id);
    setSure(null);
    void saved.remove(id).then(
      () => {
        setOne(null);
        setVersion((v) => v + 1);
      },
      (e: Error) => setErr(e.message),
    );
  };
  const delButton = (id: number) => (
    <button className={`btn ${sure === id ? 'warn' : ''}`} title="Delete it from the server (it can’t be undone)" onClick={() => del(id)} onBlur={() => setSure(null)}>
      {sure === id ? 'Delete?' : 'Delete'}
    </button>
  );

  return (
    <div className="picker-wrap" ref={ref} onClick={(e) => e.target === e.currentTarget && onClose()}>
      <section className="picker recs stt-saved" role="dialog" aria-label="Saved transcripts">
        <header>
          {one && (
            <button className="btn" onClick={() => setOne(null)} title="Back to the list">
              ‹ All
            </button>
          )}
          <h2>{one ? where(one) : 'Saved transcripts'}</h2>
          {!one && page && <span className="dim">{page.total === page.all ? page.all : `${page.total} of ${page.all}`}</span>}
          <button className="btn" aria-label="Close" onClick={onClose}>
            ✕
          </button>
        </header>
        {err && <p className="devs-note warn-text">{err}</p>}
        {one ? (
          <>
            <div className="stt-about">
              <span>{when(one.from_ms)}</span>
              <span>{span(one)}</span>
              {one.call && <span>{one.call}</span>}
              {one.radio && <span>{one.radio}</span>}
              {one.lang && <span>{spokenName(one.lang)}</span>}
            </div>
            <div className="stt-about">
              <label className="dec-check">
                <input type="checkbox" checked={o.timestamps} onChange={(e) => settings.set({ timestamps: e.target.checked })} />
                Times
              </label>
              <button className="btn" onClick={() => copy(one)}>
                {copied ? 'Copied' : 'Copy'}
              </button>
              <button className="btn" onClick={() => download(one)}>
                Download
              </button>
              {delButton(one.id)}
            </div>
            <Lines lines={one.lines.map((l, id) => ({ ...l, id, completed: true }))} timestamps={o.timestamps} autoScroll={false} font={o.font} empty="" marked={one.tx_count > 0} />
          </>
        ) : (
          <div className="ctls-body">
            <div className="picker-line">
              <input
                type="search"
                value={search}
                placeholder="Find: what was said, a frequency in kHz, a mode, a call"
                aria-label="Find a transcript"
                onChange={(e) => {
                  setSearch(e.target.value);
                  setOffset(0);
                }}
              />
            </div>
            {page && page.rows.length === 0 && <p className="picker-empty">{page.all ? 'None with that in them.' : 'No transcripts saved yet: Save in a Transcribe window keeps one.'}</p>}
            <ul className="ctls-list" aria-label="Saved transcripts, newest first">
              {(page?.rows ?? []).map((t) => (
                <li key={t.id} className="ctls-row">
                  <button className="stt-open ctls-name" title="Read it" onClick={() => read(t.id, setOne)}>
                    {when(t.from_ms)} · {where(t)}
                  </button>
                  <span className="dim">{span(t)}</span>
                  <span className="dim">
                    {t.count} line{t.count === 1 ? '' : 's'}
                    {t.tx_count ? `, ${t.tx_count} sent` : ''}
                  </span>
                  {t.call && <span className="dim">{t.call}</span>}
                  <button className="btn" aria-label="Download as a text file" title="Download as a text file" onClick={() => read(t.id, download)}>
                    ⬇
                  </button>
                  {delButton(t.id)}
                </li>
              ))}
            </ul>
            {page && page.total > saved.PAGE && (
              <div className="picker-line">
                <button className="btn" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - saved.PAGE))}>
                  Newer
                </button>
                <span className="dim">
                  {offset + 1}–{Math.min(offset + saved.PAGE, page.total)} of {page.total}
                </span>
                <button className="btn" disabled={offset + saved.PAGE >= page.total} onClick={() => setOffset(offset + saved.PAGE)}>
                  Older
                </button>
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
}
