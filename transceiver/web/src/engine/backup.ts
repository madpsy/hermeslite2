// The whole station's backup (the server's database and its data folder's files, sealed with a passphrase) and a
// backup put back: the server checks it, says what it holds, and on the go-ahead restarts with it.

/** The shortest passphrase (the server's rule too). */
export const MIN_PASSPHRASE = 8;

export function passphraseProblem(p: string, again: string): string | null {
  if ([...p].length < MIN_PASSPHRASE) return `A passphrase of ${MIN_PASSPHRASE} or more characters`;
  if (p !== again) return 'The two passphrases differ';
  return null;
}

/** What a backup holds, as the server read it. */
export interface Inside {
  meta: { created_ms: number; version: string; host: string };
  summary: { logbooks: number; qsos: number; sessions: number; radios: number; bookmarks?: number; bytes: number };
  files: number;
  restarting: boolean;
}

/** What a backup holds, said in a line. */
export function describe(i: Inside): string {
  const s = i.summary;
  const n = (k: number, one: string, many = `${one}s`) => `${k.toLocaleString()} ${k === 1 ? one : many}`;
  const when = new Date(i.meta.created_ms).toISOString().slice(0, 16).replace('T', ' ');
  return (
    `Made ${when} UTC${i.meta.host ? ` on ${i.meta.host}` : ''} by hl2trx ${i.meta.version || '?'}: ` +
    `${n(s.logbooks, 'logbook')}, ${n(s.qsos, 'QSO')}, ${n(s.sessions, 'session')}, ${n(s.radios, 'radio')}, ${s.bookmarks ? `${n(s.bookmarks, 'bookmark')}, ` : ''}${n(i.files, 'other file')}.`
  );
}

async function failure(r: Response): Promise<Error> {
  const j = (await r.json().catch(() => null)) as { error?: string } | null;
  return new Error(j?.error ?? `the server answered ${r.status}`);
}

/** A backup made: its file and the name the server gave it. */
export async function make(passphrase: string): Promise<{ blob: Blob; name: string }> {
  const r = await fetch('/api/backup', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ passphrase }) });
  if (!r.ok) throw await failure(r);
  const name = /filename="([^"]+)"/.exec(r.headers.get('content-disposition') ?? '')?.[1] ?? 'hl2trx.hl2bak';
  return { blob: await r.blob(), name };
}

/** The passphrase as a header carries it (base64 of its UTF-8). */
export function passphraseHeader(p: string): string {
  let bin = '';
  for (const b of new TextEncoder().encode(p)) bin += String.fromCharCode(b);
  return btoa(bin);
}

/** A backup sent: what it holds (`go` false), or that, and the server restarting with it (`go` true). */
export async function restore(file: Blob, passphrase: string, go: boolean): Promise<Inside> {
  const r = await fetch(`/api/restore?go=${go ? 1 : 0}`, {
    method: 'POST',
    headers: { 'content-type': 'application/octet-stream', 'x-backup-passphrase': passphraseHeader(passphrase) },
    body: file,
  });
  if (!r.ok) throw await failure(r);
  return (await r.json()) as Inside;
}

/** Waits for the server to answer again after its restart (gone first, then back), up to `ms`: whether it did. */
export async function waitForRestart(ms = 90_000, every = 1000): Promise<boolean> {
  const end = Date.now() + ms;
  let gone = false;
  while (Date.now() < end) {
    await new Promise((r) => setTimeout(r, every));
    const up = await fetch('/api/info', { cache: 'no-store' })
      .then((r) => r.ok)
      .catch(() => false);
    if (!up) gone = true;
    else if (gone) return true;
  }
  return false;
}
