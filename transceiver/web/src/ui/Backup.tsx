import { useState } from 'react';
import * as BK from '../engine/backup';

/** The whole station backed up to a file (sealed with a passphrase), or put back from one. */
export function BackupRestore() {
  const [pass, setPass] = useState('');
  const [again, setAgain] = useState('');
  const [busy, setBusy] = useState<string | null>(null);
  const [made, setMade] = useState<{ ok: boolean; text: string } | null>(null);
  const [file, setFile] = useState<File | null>(null);
  const [rpass, setRpass] = useState('');
  const [inside, setInside] = useState<BK.Inside | null>(null);
  const [typed, setTyped] = useState('');
  const [rerr, setRerr] = useState<string | null>(null);
  const problem = BK.passphraseProblem(pass, again);

  const backup = async (near: Element) => {
    setBusy('backup');
    setMade(null);
    try {
      const { blob, name } = await BK.make(pass);
      const a = near.ownerDocument.createElement('a');
      a.href = URL.createObjectURL(blob);
      a.download = name;
      a.click();
      window.setTimeout(() => URL.revokeObjectURL(a.href), 30_000);
      setMade({ ok: true, text: `Saved ${name} (${(blob.size / 1e6).toFixed(1)} MB). Keep the passphrase with it: it can't be restored without it.` });
      setPass('');
      setAgain('');
    } catch (e) {
      setMade({ ok: false, text: (e as Error).message });
    }
    setBusy(null);
  };

  const check = async () => {
    if (!file) return;
    setBusy('check');
    setRerr(null);
    setInside(null);
    try {
      setInside(await BK.restore(file, rpass, false));
    } catch (e) {
      setRerr((e as Error).message);
    }
    setBusy(null);
  };

  const go = async () => {
    if (!file) return;
    setBusy('restore');
    setRerr(null);
    try {
      await BK.restore(file, rpass, true);
      setBusy('restarting');
      const back = await BK.waitForRestart();
      if (back) window.location.reload();
      else {
        setBusy(null);
        setRerr('The server hasn’t come back yet. If it doesn’t, start it again: the backup is put in place as it starts.');
      }
    } catch (e) {
      setBusy(null);
      setRerr((e as Error).message);
    }
  };

  return (
    <section className="picker-section backup">
      <h3>Backup and restore</h3>
      <p>
        Everything this server keeps in one file: logbooks, sessions and their settings, radios, upload accounts with their passwords, LoTW certificates, its https certificate. Not the speech models (downloaded again when needed). It’s
        encrypted with the passphrase you give here, and can’t be restored without it.
      </p>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (!problem && !busy) void backup(e.currentTarget);
        }}
      >
        <div className="picker-line">
          <input type="password" autoComplete="new-password" value={pass} placeholder="Passphrase" aria-label="Backup passphrase" onChange={(e) => setPass(e.target.value)} />
          <input type="password" autoComplete="new-password" value={again} placeholder="Again" aria-label="Backup passphrase again" onChange={(e) => setAgain(e.target.value)} />
          <button className="btn primary" type="submit" disabled={problem !== null || busy !== null} title={problem ?? 'Make the backup and save it to this computer'}>
            {busy === 'backup' ? 'Making…' : 'Back up'}
          </button>
        </div>
        {pass && problem && <p className="dim">{problem}</p>}
        {made && (
          <p className={made.ok ? 'ok-text' : 'picker-error'} role="status">
            {made.text}
          </p>
        )}
      </form>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (file && rpass && !busy) void check();
        }}
      >
        <div className="picker-line">
          <input
            type="file"
            accept=".hl2bak"
            aria-label="Backup file to restore"
            onChange={(e) => {
              setFile(e.target.files?.[0] ?? null);
              setInside(null);
              setTyped('');
              setRerr(null);
            }}
          />
          <input
            type="password"
            autoComplete="off"
            value={rpass}
            placeholder="Its passphrase"
            aria-label="The backup's passphrase"
            onChange={(e) => {
              setRpass(e.target.value);
              setInside(null);
            }}
          />
          <button className="btn" type="submit" disabled={!file || !rpass || busy !== null} title="Open the backup and say what it holds (nothing is changed)">
            {busy === 'check' ? 'Checking…' : 'Check'}
          </button>
        </div>
      </form>
      {inside && (
        <div className="backup-go">
          <p>{BK.describe(inside)}</p>
          <p className="warn-text">
            Restoring replaces everything this server keeps with the backup’s, the remote-access password and the https certificate among them, then restarts the server: every page reconnects, and any radio in use is let go
            first. What’s here now is kept beside the database (before-restore-…).
          </p>
          <div className="picker-line">
            <input value={typed} placeholder="Type restore" aria-label="Type restore to confirm" onChange={(e) => setTyped(e.target.value)} />
            <button className="btn danger" type="button" disabled={typed.trim().toLowerCase() !== 'restore' || busy !== null} onClick={() => void go()}>
              {busy === 'restore' ? 'Restoring…' : busy === 'restarting' ? 'Restarting…' : 'Restore and restart'}
            </button>
          </div>
        </div>
      )}
      {busy === 'restarting' && <p role="status">The server is restarting with the backup; this page reloads when it’s back.</p>}
      {rerr && (
        <p className="picker-error" role="status">
          {rerr}
        </p>
      )}
    </section>
  );
}
