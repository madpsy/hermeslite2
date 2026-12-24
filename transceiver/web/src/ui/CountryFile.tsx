// The country file (which calls are which country: engine/cty.ts), in Radios: which one is used, a newer one fetched
// now or each week (server/src/ctyfile.rs), and back to the one that came with the program.

import { useEffect, useState } from 'react';
import { onReady } from '../engine/cty';

export interface CtyInfo {
  /** YYYYMMDD. */
  version: string;
  countries: number;
  built_in: boolean;
  /** The built-in one's version. */
  shipped: string;
  weekly: boolean;
  /** When country-files.com last answered (0: never asked). */
  checked_ms: number;
  error: string;
  /** A fetch just made: whether it brought another. */
  new?: boolean;
}

/** "20261221" as "21 December 2026". */
export function versionDate(v: string): string {
  const d = new Date(`${v.slice(0, 4)}-${v.slice(4, 6)}-${v.slice(6, 8)}T00:00:00Z`);
  return Number.isNaN(d.getTime()) ? v || 'unknown' : d.toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' });
}

async function ask(path: string, method = 'GET', body?: unknown): Promise<CtyInfo | null> {
  const r = await fetch(path, { method, cache: 'no-store', headers: body ? { 'content-type': 'application/json' } : undefined, body: body ? JSON.stringify(body) : undefined });
  if (!r.ok) throw new Error(`the server said ${r.status}`);
  return (await r.json()) as CtyInfo;
}

export function CountryFile() {
  const [i, setI] = useState<CtyInfo | null>(null);
  const [said, setSaid] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let gone = false;
    const read = () =>
      void ask('/api/cty')
        .then((x) => !gone && setI(x))
        .catch(() => {}); // (not for those who may only listen: nothing shown)
    read();
    // (and as another takes its place, here or from another page)
    const off = onReady(read);
    return () => {
      gone = true;
      off();
    };
  }, []);
  if (!i) return null;
  const run = async (f: () => Promise<CtyInfo | null>, say: (x: CtyInfo) => { ok: boolean; text: string } | null) => {
    setBusy(true);
    setSaid(null);
    try {
      const x = await f();
      if (x) {
        setI(x);
        setSaid(say(x));
      }
    } catch (e) {
      setSaid({ ok: false, text: `That didn’t work: ${(e as Error).message}` });
    }
    setBusy(false);
  };
  const failed = !said && i.error;
  return (
    <section className="picker-section country-file">
      <h3>
        Country file <span className="ok-text">{versionDate(i.version)}</span>
      </h3>
      <p>
        Which calls are which country (cty.dat, from country-files.com): {i.countries} countries, {i.built_in ? 'as it came with this program' : 'downloaded'}
        {i.checked_ms > 0 && `, last checked ${new Date(i.checked_ms).toLocaleDateString('en-GB', { day: 'numeric', month: 'long' })}`}.
      </p>
      <div className="picker-line">
        <button
          className="btn"
          disabled={busy}
          onClick={() =>
            void run(
              () => ask('/api/cty/fetch', 'POST'),
              (x) => (x.error ? { ok: false, text: x.error } : x.new ? { ok: true, text: `Updated to ${versionDate(x.version)}: in use now` } : { ok: true, text: 'This is the newest' }),
            )
          }
        >
          {busy ? 'Checking…' : 'Check for a newer one'}
        </button>
        <label className="dec-check">
          <input type="checkbox" checked={i.weekly} disabled={busy} onChange={(e) => void run(() => ask('/api/cty', 'PUT', { weekly: e.target.checked }), () => null)} />
          Every week
        </label>
        {!i.built_in && (
          <button
            className="btn"
            disabled={busy}
            title={`Back to the one this program came with (${versionDate(i.shipped)}); it stays until you check again`}
            onClick={() => void run(() => ask('/api/cty', 'DELETE'), (x) => ({ ok: true, text: `Back to ${versionDate(x.version)}; the weekly check is off` }))}
          >
            Use the built-in one
          </button>
        )}
      </div>
      {(said || failed) && (
        <p className={said?.ok ? 'ok-text' : 'dec-warn'} role="status">
          {said ? said.text : `Last check: ${i.error}`}
        </p>
      )}
    </section>
  );
}
