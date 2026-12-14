import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import * as FW from '../engine/firmware';
import type { RadioInfo } from '../wire/gen/control_pb';

/** A radio's gateware against the newest release's, in words. */
export const STANDING: Record<FW.Standing, string> = { behind: 'update available', current: 'up to date', ahead: 'newer than the release (a test build?)' };

/** The update running or last run, polled while one runs (every row's panel shares it). */
function useJob(open: boolean): [FW.FwJob | null, (j: FW.FwJob | null) => void] {
  const [job, setJob] = useState<FW.FwJob | null>(null);
  useEffect(() => {
    if (!open) return;
    let live = true;
    let t = 0;
    const tick = async () => {
      const j = await FW.job().catch(() => undefined);
      if (!live) return;
      if (j !== undefined) setJob(j);
      t = window.setTimeout(tick, FW.running(j) ? 500 : 3000);
    };
    void tick();
    return () => {
      live = false;
      window.clearTimeout(t);
    };
  }, [open]);
  return [job, setJob];
}

/** A radio's gateware: an image of the newest release (the one hl2trx needs chosen) or a file, flashed with two
 *  clicks; the progress, and what came back. */
export function Gateware({ r, open }: { r: RadioInfo; open: boolean }) {
  const bound = useStore((s) => s.bound);
  const send = useStore((s) => s.send);
  const [list, setList] = useState<FW.FwList | null>(null);
  const [loading, setLoading] = useState(false);
  const [choice, setChoice] = useState<string>('');
  const [file, setFile] = useState<File | null>(null);
  const [sure, setSure] = useState(false);
  const [err, setErr] = useState('');
  const [job, setJob] = useJob(open);
  const fileInput = useRef<HTMLInputElement>(null);

  const load = async (refresh = false) => {
    setLoading(true);
    try {
      const l = await FW.list(refresh);
      setList(l);
      setChoice((c) => c || l.release?.images.find((i) => i.recommended)?.name || l.release?.images[0]?.name || '');
    } catch (e) {
      setErr((e as Error).message);
    }
    setLoading(false);
  };
  useEffect(() => {
    if (open && !list && !loading) void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  useEffect(() => {
    if (!sure) return;
    const t = window.setTimeout(() => setSure(false), 6000);
    return () => window.clearTimeout(t);
  }, [sure]);

  const mine = bound === r.radioId;
  // (another session's hold: the server says whether it's free, a hold no page uses any more is)
  const heldElsewhere = !!r.holder && !r.holder.you;
  const thisJob = job && job.radio === r.radioId ? job : null;
  const another = !!job && FW.running(job) && job.radio !== r.radioId;
  const name = choice === 'file' ? file?.name : choice;

  const go = async () => {
    setSure(false);
    setErr('');
    try {
      if (mine) {
        // (this page's hold released first; the server refuses a radio someone is using)
        send({ case: 'radioRelease', value: { radioId: r.radioId } } as never);
        for (let i = 0; i < 30 && useStore.getState().bound === r.radioId; i++) await new Promise((ok) => setTimeout(ok, 100));
      }
      const j = choice === 'file' ? await FW.flashFile(r.radioId, file!) : await FW.flashRelease(r.radioId, list!.release!.tag, choice);
      setJob(j);
    } catch (e) {
      setErr((e as Error).message);
    }
  };

  if (thisJob && FW.running(thisJob)) {
    return (
      <div className="fw">
        <p className="fw-now">
          Flashing <b>{thisJob.image}</b> <span className="dim">({thisJob.source})</span>
        </p>
        <div className="fw-bar" role="progressbar" aria-valuenow={FW.overall(thisJob)} aria-valuemin={0} aria-valuemax={100}>
          <span style={{ width: `${FW.overall(thisJob)}%` }} />
        </div>
        <p className="fw-stage">{FW.stageText(thisJob)}</p>
        {thisJob.warnings.map((w) => (
          <p className="fw-warn" key={w}>
            {w}
          </p>
        ))}
        <p className="dim">Leave the radio powered and connected until it’s back (about a minute).</p>
      </div>
    );
  }

  const images = list?.release?.images ?? [];
  const newest = FW.newestGateware(list?.release);
  const st = FW.gatewareStanding(r, list?.release);
  const ready = !!name && (choice !== 'file' || !!file) && !another;
  return (
    <div className="fw">
      {thisJob && (
        <p className={thisJob.stage === 'done' ? 'fw-done' : 'fw-error'} role="status">
          {FW.stageText(thisJob)}
          {thisJob.warnings.length > 0 && <span className="dim"> {thisJob.warnings.join(' ')}</span>}
        </p>
      )}
      <p className="dim">
        This radio: gateware {r.gateware || 'unknown'}
        {list?.release && (
          <>
            {' · '}
            {newest ? (
              <>
                newest{' '}
                <a href={list.release.url} target="_blank" rel="noreferrer" title={`In release ${list.release.tag}`}>
                  {newest}
                </a>
                {st && <span className={`fw-standing ${st.standing}`}> · {STANDING[st.standing]}</span>}
              </>
            ) : (
              <>
                the newest{' '}
                <a href={list.release.url} target="_blank" rel="noreferrer">
                  release
                </a>{' '}
                doesn’t say its gateware version
              </>
            )}
          </>
        )}
        {' · '}
        <button className="linklike" disabled={loading} onClick={() => void load(true)}>
          {loading ? 'checking…' : 'check again'}
        </button>
      </p>
      {list?.error && <p className="fw-error">Couldn’t list the release: {list.error}</p>}
      <div className="fw-list" role="radiogroup" aria-label="Gateware image">
        {images.map((i) => (
          <label key={i.name} className={`fw-opt ${choice === i.name ? 'on' : ''}`}>
            <input type="radio" name={`fw-${r.radioId}`} checked={choice === i.name} onChange={() => setChoice(i.name)} />
            <span>
              <b>{i.name}</b>
              {i.version && <span className="dim"> {i.version}</span>}
              {i.recommended && <em className="fw-rec">recommended</em>}
              <small>{i.about}</small>
            </span>
          </label>
        ))}
        <label className={`fw-opt ${choice === 'file' ? 'on' : ''}`}>
          <input type="radio" name={`fw-${r.radioId}`} checked={choice === 'file'} onChange={() => (setChoice('file'), file || fileInput.current?.click())} />
          <span>
            <b>{file ? file.name : 'A file of your own…'}</b>
            <small>
              An .rbf with its board in its name (hl2b5up_…).{' '}
              <button className="linklike" onClick={() => fileInput.current?.click()}>
                {file ? 'Another file' : 'Choose'}
              </button>
            </small>
          </span>
          <input
            ref={fileInput}
            type="file"
            accept=".rbf"
            hidden
            onChange={(e) => {
              const f = e.target.files?.[0];
              if (f) (setFile(f), setChoice('file'));
            }}
          />
        </label>
      </div>
      {err && <p className="fw-error">{err}</p>}
      <div className="fw-go">
        <button className={`btn ${sure ? 'warn' : 'primary'}`} disabled={!ready} onClick={() => (sure ? void go() : setSure(true))}>
          {sure ? `Click again: erase and write ${name}` : mine ? `Release and flash ${name ?? ''}` : `Flash ${name ?? ''}`}
        </button>
        <span className="dim">
          {heldElsewhere && !sure
            ? `Held by ${r.holder?.user}: it can be flashed once no page is using it.`
            : another
              ? `${job?.radio_name} is being flashed: one at a time.`
              : sure
                ? 'About a minute; the radio restarts. If it ever fails, power-cycle it: it starts its factory gateware and can be flashed again.'
                : 'Checked against the release’s SHA256SUMS and the radio’s board before anything is written.'}
        </span>
      </div>
    </div>
  );
}
