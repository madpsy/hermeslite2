// (Signing in happens on the start page, ui/Start.tsx.)

export function signOut(): void {
  void fetch('/api/logout', { method: 'POST' }).finally(() => location.assign(location.pathname));
}

/** Back to the start page, to choose another session (what's unsaved goes first). */
export function switchSession(): void {
  void import('../engine/kv').then(({ kv }) => kv.flush()).finally(() => location.assign(location.pathname));
}
