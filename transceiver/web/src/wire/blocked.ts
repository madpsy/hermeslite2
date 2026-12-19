// This page's address has been blocked on the server (its operator's doing), or the password changed. The server closes
// its sockets with a code of its own: loading again shows the page that says it's blocked (as everything else is
// answered then), or the sign-in.

export const CLOSED_BLOCKED = 4403;

let gone = false;

/** Loaded again: blocked, it shows the page that says so; signed out, the sign-in. */
export function blocked(): void {
  if (gone) return;
  gone = true;
  location.reload();
}

/** What the server's answer to /api/info says about a socket refused: blocked, signed out (its sign-in gone, as
 *  when the server restarted: a page loaded again shows the sign-in), or neither (away: the socket tries again). */
export function refusal(status: number, info: unknown): 'blocked' | 'signed out' | null {
  if (status === 403) return 'blocked';
  const i = (info ?? {}) as { access?: unknown; auth?: unknown };
  return status === 200 && i.access === 'none' && i.auth === 'token' ? 'signed out' : null;
}

/** A socket closed before it opened: refused because of a block, or a sign-in gone? (The sockets don't say why.) */
export function askBlocked(): void {
  void fetch('/api/info', { cache: 'no-store' })
    .then(async (r) => refusal(r.status, r.status === 200 ? await r.json().catch(() => null) : null))
    .then(
      (why) => why && blocked(),
      () => {}, // (the server's away: the socket tries again)
    );
}
