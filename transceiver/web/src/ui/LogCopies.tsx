/** The ADIF copies (in the Logbooks window): each logbook written to a folder of the server's by itself, on or off,
 *  where, how many days' kept, and how the last went. */
import { useEffect, useState } from 'react';
import * as B from '../engine/logbatch';
import * as LB from '../engine/logbook';

export function LogCopies() {
  const [c, setC] = useState<B.Copies | null>(null);
  const [dir, setDir] = useState('');
  const [keep, setKeep] = useState('14');
  const [msg, setMsg] = useState<{ text: string; bad: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const take = (x: B.Copies) => {
    setC(x);
    setDir(x.dir || (x.suggested ?? ''));
    setKeep(String(x.keep));
  };
  useEffect(() => {
    void B.copies().then(take, (e: Error) => setMsg({ text: e.message, bad: true }));
    // (what it wrote since, and what went wrong: the folder being typed left alone)
    return LB.onChange(() => void B.copies().then((x) => setC(x), () => {}));
  }, []);
  const run = async (f: () => Promise<B.Copies>, done: (x: B.Copies) => string) => {
    setBusy(true);
    try {
      const x = await f();
      take(x);
      setMsg(x.error ? null : { text: done(x), bad: false });
    } catch (e) {
      setMsg({ text: (e as Error).message, bad: true });
    } finally {
      setBusy(false);
    }
  };
  const n = Math.round(Number(keep));
  const nOk = Number.isFinite(n) && n >= 1 && n <= 366;
  const save = (on: boolean) => void run(() => B.saveCopies({ on, dir: dir.trim(), keep: nOk ? n : 14 }), (x) => (x.on ? 'On: a copy is written after changes, and every day' : 'Off: the copies already written stay'));
  const changed = !!c && (dir.trim() !== (c.dir || (c.suggested ?? '')) || String(c.keep) !== keep);
  const latest = c?.last.length ? Math.max(...c.last.map((l) => l.at_ms)) : 0;
  return (
    <div className="picker-section">
      <h3 className="log-scp-h">ADIF copies</h3>
      <p className="dim">Every logbook written as an ADIF file into a folder on the server: soon after changes, and once a day. Choose another disk, or a folder that’s synchronised elsewhere, to be safe if this one fails.</p>
      <label className="dec-check">
        <input type="checkbox" checked={!!c?.on} disabled={!c || busy || (!c.on && !dir.trim())} onChange={(e) => save(e.target.checked)} /> Keep ADIF copies
      </label>
      <div className="picker-line">
        <label className="log-f log-copies-dir">
          <span className="st-l">Folder on the server</span>
          <input value={dir} size={44} spellCheck={false} placeholder="/mnt/backup/logs" onChange={(e) => setDir(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && changed && save(!!c?.on)} />
        </label>
        <label className="log-f" title="One file a day for each logbook: the latest this many are kept">
          <span className="st-l">Days kept</span>
          <input value={keep} size={4} inputMode="numeric" onChange={(e) => setKeep(e.target.value.replace(/\D/g, ''))} />
        </label>
        {changed && (
          <button className="btn primary" disabled={busy || !dir.trim() || !nOk} onClick={() => save(!!c?.on)}>
            Save
          </button>
        )}
        <button className="btn" disabled={busy || !c?.on || changed} title={c?.on ? 'Write them all now' : 'Switch the copies on first'} onClick={() => void run(B.copyNow, () => 'Written')}>
          Copy now
        </button>
      </div>
      {c?.error && (
        <p className="log-bad" role="alert">
          The last copy failed: {c.error}
        </p>
      )}
      {msg && <p className={msg.bad ? 'log-bad' : 'log-ok'}>{msg.text}</p>}
      {c?.on && !c.error && (
        <p className="dim">
          {latest ? `Last written ${new Date(latest).toISOString().slice(0, 16).replace('T', ' ')} UTC: ${c.last.map((l) => `${l.file} (${B.nQsos(l.qsos)})`).join(', ')}` : 'None written yet: the first comes in a minute or so.'}
        </p>
      )}
    </div>
  );
}
