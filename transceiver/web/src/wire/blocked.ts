// This page's address has been blocked on the server (its operator's doing). The server closes its sockets with a code
// of its own, and answers everything else with a page that says so: loading again shows it.

export const CLOSED_BLOCKED = 4403;

let gone = false;

export function blocked(): void {
  if (gone) return;
  gone = true;
  location.reload();
}

/** A socket closed before it opened: refused because of a block? (The sockets don't say why.) */
export function askBlocked(): void {
  void fetch('/api/info', { cache: 'no-store' }).then(
    (r) => r.status === 403 && blocked(),
    () => {}, // (the server's away: the socket tries again)
  );
}
